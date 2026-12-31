//! The manifest of a Common Data Model folder (`*.manifest.cdm.json`) and the schema documents it
//! names, turned into the shape of a `model.json`, which [`crate::cdm`] reads.
//!
//! Role: convert model (import-mode)
//!
//! Source: Microsoft Learn, "The Common Data Model Manifest object" and the object model's
//! `CdmDataFormat` (docs/formats/import-sources.md). Schema documents are read from the
//! manifest's own folder only: a path into another storage, or out of the folder, is not followed. Neither
//! are the links of a pattern's folder.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

use crate::cdm::{list, text};
use crate::readers::{MAX_OBJECTS, Note};
use crate::unread::Unread;

/// Most levels of attribute groups followed.
const MAX_GROUPS: usize = 32;
/// The end of a schema document's name.
const DOCUMENT: &str = ".cdm.json/";

/// A `model.json` made of a manifest, and what is said of it.
pub(crate) struct Converted {
    pub model: Value,
    pub notes: Vec<Note>,
    pub unread: Unread,
}

/// Whether `v` is a manifest, not a `model.json`.
pub(crate) fn is_manifest(v: &Value) -> bool {
    v.get("manifestName").is_some()
        || list(v, "entities")
            .iter()
            .any(|e| e.get("entityName").is_some() && e.get("name").is_none())
}

/// Where a manifest's own files are read: its folder and what is under it.
pub(crate) trait Lake {
    /// The first manifest's own file, by its path under the folder.
    fn own(&self) -> PathBuf;
    /// The JSON document at `rel`, a path under the folder.
    fn document(&mut self, rel: &Path) -> Result<Value, String>;
    /// The files under `rel`, at most [`MAX_FILES`], each by its path under it, `/` between folders.
    fn files(&mut self, rel: &Path) -> Result<Vec<String>, String>;
}

/// Most files one partition pattern stands for.
pub(crate) const MAX_FILES: usize = 10_000;
/// Most manifests in one another.
const MAX_MANIFESTS: usize = 256;
const MAX_NESTED: usize = 16;

/// A corpus path that a document in the folder `base` writes, as a path under the first manifest's folder;
/// `None`: another storage's (`adls:/…`), or one that leaves the folder.
pub(crate) fn inside(path: &str, base: &Path) -> Option<PathBuf> {
    let p = path.strip_prefix("local:").unwrap_or(path);
    let from_root = p.starts_with('/');
    let p = p.trim_start_matches('/');
    if p.is_empty() || p.contains([':', '\\', '\0']) {
        return None;
    }
    let mut out = if from_root {
        PathBuf::new()
    } else {
        base.to_path_buf()
    };
    for c in Path::new(p).components() {
        match c {
            Component::Normal(name) => out.push(name),
            Component::CurDir => {}
            Component::ParentDir if out.pop() => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// The `dataType` of `model.json` for an attribute's `dataFormat`, else its `dataType`.
fn data_type(a: &Value) -> &'static str {
    let named = |k: &str| match a.get(k) {
        Some(Value::String(s)) => Some(s.as_str()),
        Some(o) => text(o, "dataTypeReference"),
        None => None,
    };
    let t = named("dataFormat")
        .or_else(|| named("dataType"))
        .unwrap_or_default();
    match t.to_ascii_lowercase().as_str() {
        "int16" | "int32" | "int64" | "integer" | "biginteger" | "smallinteger" => "int64",
        "float" | "double" => "double",
        "decimal" => "decimal",
        "date" => "date",
        "time" => "time",
        "datetime" => "dateTime",
        "datetimeoffset" => "dateTimeOffset",
        "boolean" => "boolean",
        _ => "string",
    }
}

/// The attributes of a schema document's entity, its groups' members in their place.
fn attributes(of: &[Value], out: &mut Vec<Value>, unread: &mut Unread, depth: usize) {
    for a in of {
        if out.len() >= MAX_OBJECTS {
            return;
        }
        if let Some(name) = a.as_str() {
            out.push(json!({"name": name, "dataType": "string"}));
            continue;
        }
        let Some(o) = a.as_object() else { continue };
        if let Some(g) = o.get("attributeGroupReference") {
            let members = list(g, "members");
            if members.is_empty() || depth >= MAX_GROUPS {
                unread.add("schema: hasAttributes[].attributeGroupReference");
            } else {
                attributes(members, out, unread, depth.saturating_add(1));
            }
            continue;
        }
        let Some(name) = text(a, "name").filter(|_| o.get("entity").is_none()) else {
            // an attribute that is another entity: its columns are those of the resolved document
            unread.add("schema: hasAttributes[] that is an entity");
            continue;
        };
        unread.object(
            "schema: hasAttributes[]",
            o,
            &["name", "dataType", "dataFormat", "description"],
        );
        let mut one = json!({"name": name, "dataType": data_type(a)});
        if let Some(d) = text(a, "description") {
            one["description"] = json!(d);
        }
        out.push(one);
    }
}

/// The arguments of trait `name` among `traits`, by name.
fn trait_arguments(traits: &[Value], name: &str) -> Option<HashMap<String, String>> {
    let of = |t: &Value| {
        t.as_str()
            .or_else(|| text(t, "traitReference"))
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    };
    let t = traits.iter().find(|t| of(t))?;
    let args = list(t, "arguments").iter().filter_map(|a| {
        let v = match a.get("value")? {
            Value::String(s) => s.clone(),
            v => v.to_string(),
        };
        Some((text(a, "name")?.to_ascii_lowercase(), v))
    });
    Some(args.collect())
}

/// The trait of a partition that holds changes, its argument `type` saying which.
const INCREMENTAL: &str = "is.partition.incremental";

/// A partition of a manifest as one of a `model.json`; `None` when its file is not in the folder.
fn partition(p: &Value, (folder, base): (&Path, &Path), unread: &mut Unread) -> Option<Value> {
    if let Some(o) = p.as_object() {
        // its name, its arguments and its dates describe one file of the table
        unread.object(
            "entities[].dataPartitions[]",
            o,
            &[
                "name",
                "explanation",
                "location",
                "exhibitsTraits",
                "arguments",
                "refreshTime",
                "inferred",
                "lastFileStatusCheckTime",
                "lastFileModifiedTime",
            ],
        );
    }
    let location = text(p, "location")?;
    let file = if location.starts_with("https://") || location.starts_with("http://") {
        location.to_string()
    } else if let Some(rel) = inside(location, base) {
        // the manifest writes `/`: the parts joined as the system writes a path
        let file: std::path::PathBuf = folder.join(rel).components().collect();
        file.display().to_string()
    } else {
        unread.add("entities[].dataPartitions[].location in another storage");
        return None;
    };
    let traits = list(p, "exhibitsTraits");
    let settings = if trait_arguments(traits, "is.partition.format.parquet").is_some() {
        json!({"$type": "ParquetFormatSettings"})
    } else {
        let args = trait_arguments(traits, "is.partition.format.CSV").unwrap_or_default();
        let mut f = json!({"$type": "CsvFormatSettings"});
        for (k, key) in [
            ("delimiter", "delimiter"),
            ("quotestyle", "quoteStyle"),
            ("csvstyle", "csvStyle"),
            ("encoding", "encoding"),
        ] {
            if let Some(v) = args.get(k) {
                f[key] = json!(v);
            }
        }
        f["columnHeaders"] = json!(
            args.get("columnheaders")
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        );
        f
    };
    for t in traits {
        let name = t
            .as_str()
            .or_else(|| text(t, "traitReference"))
            .unwrap_or_default();
        if ![
            "is.partition.format.csv",
            "is.partition.format.parquet",
            "is.partition.size",
            INCREMENTAL,
        ]
        .iter()
        .any(|k| name.eq_ignore_ascii_case(k))
        {
            let short: String = name.chars().take(100).collect();
            unread.add(&format!("entities[].dataPartitions[].exhibitsTraits: {short}"));
        }
    }
    Some(json!({"location": file, "fileFormatSettings": settings}))
}

/// A glob pattern as a regular expression: `?` is one character, `*` any but `/`, `**` any.
fn glob(pattern: &str) -> String {
    let (mut out, mut chars) = (String::new(), pattern.chars().peekable());
    while let Some(c) = chars.next() {
        match c {
            '*' if chars.next_if_eq(&'*').is_some() => {
                // (`**/` is no folder too)
                match chars.next_if_eq(&'/') {
                    Some(_) => out.push_str("(?:.*/)?"),
                    None => out.push_str(".*"),
                }
            }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            c => out.push_str(&regex::escape(c.encode_utf8(&mut [0; 4]))),
        }
    }
    out
}

/// The partitions the pattern `p` stands for: a file each, of those there now, in the order of their paths.
fn matched(p: &Value, base: &Path, lake: &mut dyn Lake) -> Result<Vec<Value>, String> {
    let root = text(p, "rootLocation").unwrap_or_default();
    let place = match root.trim_matches('/') {
        "" | "." => base.to_path_buf(),
        _ => inside(root, base).ok_or("its files are in another storage")?,
    };
    let written = match (text(p, "globPattern"), text(p, "regularExpression")) {
        (Some(g), _) => glob(g.trim_start_matches('/')),
        (None, Some(r)) => r.to_string(),
        (None, None) => return Err("it gives no pattern".into()),
    };
    // the whole path under the root, which some write with its first `/`
    let pattern = regex::RegexBuilder::new(&format!("^(?:{written})$"))
        .size_limit(1 << 20)
        .build()
        .map_err(|_| "its regular expression does not read".to_string())?;
    let mut files = lake.files(&place)?;
    files
        .retain(|f| !f.ends_with(".cdm.json") && (pattern.is_match(f) || pattern.is_match(&format!("/{f}"))));
    files.sort();
    let shown = place.components().filter_map(|c| match c {
        Component::Normal(n) => n.to_str(),
        _ => None,
    });
    let under: String = shown.flat_map(|n| ["/", n]).collect();
    let of = |f: String| json!({"location": format!("local:{under}/{f}"), "exhibitsTraits": p.get("exhibitsTraits")});
    Ok(files.into_iter().map(of).collect())
}

/// Whether the partition `p` holds rows to be added, beside those that are there.
fn adds_rows(p: &Value) -> bool {
    trait_arguments(list(p, "exhibitsTraits"), INCREMENTAL)
        .and_then(|a| a.get("type").cloned())
        .is_some_and(|t| t.eq_ignore_ascii_case("insert"))
}

/// The entities, relationships and remarks of a manifest and of those it holds.
struct Reader<'a> {
    folder: &'a Path,
    lake: &'a mut dyn Lake,
    unread: Unread,
    notes: Vec<Note>,
    entities: Vec<Value>,
    /// The entities by the path relationships name them with, from the first manifest's folder.
    by_path: HashMap<String, String>,
    names: HashSet<String>,
    relationships: Vec<Value>,
    /// The manifests read.
    read: HashSet<PathBuf>,
    /// Entities of other manifests: their name, their path and where the manifest is.
    elsewhere: Vec<(String, String, Option<PathBuf>)>,
}

/// The `model.json` manifest `v` stands for. `folder`: where it is; its schema documents, the files of its
/// patterns and the manifests in it are read through `lake`.
pub(crate) fn convert(v: &Value, folder: &Path, lake: &mut dyn Lake) -> Result<Converted, String> {
    let mut r = Reader {
        folder,
        lake,
        unread: Unread::default(),
        notes: Vec::new(),
        entities: Vec::new(),
        by_path: HashMap::new(),
        names: HashSet::new(),
        relationships: Vec::new(),
        read: HashSet::new(),
        elsewhere: Vec::new(),
    };
    let own = r.lake.own();
    r.read.insert(own);
    r.manifest(v, Path::new(""), 0)?;
    let mut references = Vec::new();
    for (name, path, manifest) in std::mem::take(&mut r.elsewhere) {
        // (its entities are those of a manifest read above)
        if manifest.is_some_and(|m| r.read.contains(&m)) {
            continue;
        }
        let source = path.rsplit('/').next().unwrap_or(&name);
        references.push(json!({"id": path, "location": path}));
        r.entities
            .push(json!({"$type": "ReferenceEntity", "name": name, "source": source, "modelId": path}));
    }
    let mut model =
        json!({"entities": r.entities, "relationships": r.relationships, "referenceModels": references});
    for (k, from) in [("name", "manifestName"), ("description", "explanation")] {
        if let Some(t) = text(v, from) {
            model[k] = json!(t);
        }
    }
    Ok(Converted {
        model,
        notes: r.notes,
        unread: r.unread,
    })
}

impl Reader<'_> {
    fn note(&mut self, kind: &'static str, said: String, names: &[(&'static str, &str)]) {
        if self.notes.len() < MAX_OBJECTS {
            self.notes.push(Note::new(kind, said, names));
        }
    }

    /// Reads the manifest `v` of the folder `base`.
    fn manifest(&mut self, v: &Value, base: &Path, depth: usize) -> Result<(), String> {
        let entities = list(v, "entities");
        if self.entities.len().saturating_add(entities.len()) > MAX_OBJECTS {
            return Err(format!("the manifest: more than {MAX_OBJECTS} entities"));
        }
        if let Some(o) = v.as_object() {
            self.unread.object(
                "",
                o,
                &[
                    "$schema",
                    "manifestName",
                    "explanation",
                    "jsonSchemaSemanticVersion",
                    "schemaVersion",
                    "documentVersion",
                    "imports",
                    "entities",
                    "relationships",
                    "subManifests",
                    "lastFileStatusCheckTime",
                    "lastFileModifiedTime",
                    "lastChildFileModifiedTime",
                ],
            );
        }
        for e in entities {
            self.entity(e, base, text(v, "manifestName").unwrap_or_default());
        }
        // (their entities first: a relationship may be between two manifests)
        for sub in list(v, "subManifests").iter().take(MAX_MANIFESTS) {
            self.sub_manifest(sub, base, depth)?;
        }
        for r in list(v, "relationships").iter().take(MAX_OBJECTS) {
            self.relationship(r, base);
        }
        Ok(())
    }

    fn sub_manifest(&mut self, sub: &Value, base: &Path, depth: usize) -> Result<(), String> {
        if let Some(o) = sub.as_object() {
            let known = [
                "manifestName",
                "definition",
                "explanation",
                "lastFileStatusCheckTime",
                "lastFileModifiedTime",
            ];
            self.unread.object("subManifests[]", o, &known);
        }
        let path = text(sub, "definition").unwrap_or_default();
        let name = text(sub, "manifestName").unwrap_or(path);
        let place = inside(path, base);
        if place.as_ref().is_some_and(|p| self.read.contains(p)) {
            return Ok(());
        }
        let document = match &place {
            None => Err("its path is not in the folder".to_string()),
            Some(_) if depth >= MAX_NESTED || self.read.len() >= MAX_MANIFESTS => {
                Err("too many manifests in one another".into())
            }
            Some(p) => self.lake.document(p),
        };
        match (document, place) {
            (Ok(v), Some(p)) => {
                let under = p.parent().unwrap_or(Path::new("")).to_path_buf();
                self.read.insert(p);
                self.manifest(&v, &under, depth.saturating_add(1))
            }
            (document, _) => {
                let why = document.err().unwrap_or_default();
                self.note(
                    "no_manifest",
                    format!(
                        "the manifest `{name}` (`{path}`) is not read ({why}): its entities are left out"
                    ),
                    &[("manifest", name), ("document", path)],
                );
                Ok(())
            }
        }
    }

    fn entity(&mut self, e: &Value, base: &Path, manifest: &str) {
        let Some(name) = text(e, "entityName") else {
            self.unread.add("entities[] without a name");
            return;
        };
        let path = text(e, "entityPath")
            .or_else(|| text(e, "entitySchema"))
            .unwrap_or_default();
        let elsewhere = path.contains(".manifest.cdm.json/")
            || text(e, "type").is_some_and(|t| t.eq_ignore_ascii_case("ReferencedEntity"));
        if elsewhere {
            let of = path.rsplit_once('/').and_then(|(file, _)| inside(file, base));
            self.elsewhere.push((name.to_string(), path.to_string(), of));
            return;
        }
        // two manifests may name an entity the same
        let mut table = name.to_string();
        if self.names.contains(&table.to_lowercase()) {
            table = format!("{name} ({manifest})");
        }
        let mut n = 1usize;
        while !self.names.insert(table.to_lowercase()) {
            n = n.saturating_add(1);
            table = format!("{name} ({manifest} {n})");
        }
        self.by_path.insert(key(path, base), table.clone());
        if let Some(o) = e.as_object() {
            self.unread.object(
                "entities[]",
                o,
                &[
                    "type",
                    "entityName",
                    "entityPath",
                    "entitySchema",
                    "explanation",
                    "dataPartitions",
                    "dataPartitionPatterns",
                    "incrementalPartitions",
                    "incrementalPartitionPatterns",
                    "lastFileStatusCheckTime",
                    "lastFileModifiedTime",
                    "lastChildFileModifiedTime",
                ],
            );
        }
        let mut cols = Vec::new();
        let document = path
            .split_once(DOCUMENT)
            .and_then(|(file, entity)| Some((inside(&format!("{file}.cdm.json"), base)?, entity)));
        let schema = match &document {
            Some((file, entity)) => self.lake.document(file).map(|d| (d, *entity)),
            None => Err("its path is not in the folder".to_string()),
        };
        match schema {
            Ok((doc, entity)) => {
                let all = list(&doc, "definitions");
                let found = all
                    .iter()
                    .find(|d| text(d, "entityName").is_some_and(|n| n.eq_ignore_ascii_case(entity)));
                if let Some(d) = found {
                    if d.get("extendsEntity").is_some_and(|x| !x.is_null() && x != "CdmEntity") {
                        self.unread.add("schema: extendsEntity");
                    }
                    attributes(list(d, "hasAttributes"), &mut cols, &mut self.unread, 0);
                }
            }
            Err(why) => self.note(
                "no_schema",
                format!("entity `{name}`: its schema document `{path}` is not read ({why}): its table has no columns"),
                &[("entity", name), ("document", path)],
            ),
        }
        let partitions = self.partitions(e, name, base);
        let mut one =
            json!({"$type": "LocalEntity", "name": table, "attributes": cols, "partitions": partitions});
        if let Some(d) = text(e, "explanation") {
            one["description"] = json!(d);
        }
        self.entities.push(one);
    }

    /// The files of the entity `e`: those it names, those its patterns find and those that add rows to them.
    fn partitions(&mut self, e: &Value, name: &str, base: &Path) -> Vec<Value> {
        let mut all: Vec<Value> = list(e, "dataPartitions")
            .iter()
            .take(MAX_OBJECTS)
            .cloned()
            .collect();
        all.extend(self.found(e, "dataPartitionPatterns", name, base));
        let mut changes: Vec<Value> = list(e, "incrementalPartitions")
            .iter()
            .take(MAX_OBJECTS)
            .cloned()
            .collect();
        changes.extend(self.found(e, "incrementalPartitionPatterns", name, base));
        let (added, others): (Vec<Value>, Vec<Value>) = changes.into_iter().partition(adds_rows);
        if !others.is_empty() {
            let count = others.len().to_string();
            self.note(
                "changes_not_applied",
                format!(
                    "entity `{name}`: {count} files of changed or deleted rows are not applied: its table has the rows \
                     as they were before"
                ),
                &[("entity", name), ("count", &count)],
            );
        }
        all.extend(added);
        // a file that is named and that a pattern finds too is one
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for p in all.iter().take(MAX_OBJECTS) {
            let made = partition(p, (self.folder, base), &mut self.unread);
            out.extend(made.filter(|m| seen.insert(m["location"].to_string())));
        }
        out
    }

    /// The partitions of the patterns `at` of an entity.
    fn found(&mut self, e: &Value, at: &str, name: &str, base: &Path) -> Vec<Value> {
        let mut out = Vec::new();
        for p in list(e, at).iter().take(MAX_NESTED) {
            if let Some(o) = p.as_object() {
                let known = [
                    "name",
                    "explanation",
                    "rootLocation",
                    "globPattern",
                    "regularExpression",
                    "parameters",
                    "exhibitsTraits",
                    "lastFileStatusCheckTime",
                    "lastFileModifiedTime",
                ];
                self.unread.object(&format!("entities[].{at}[]"), o, &known);
            }
            let pattern = text(p, "name")
                .or_else(|| text(p, "rootLocation"))
                .unwrap_or_default();
            let files = matched(p, base, self.lake);
            let (said, count) = match &files {
                Err(why) => (format!("is not read ({why})"), 0),
                Ok(f) if f.is_empty() => ("finds no file".to_string(), 0),
                Ok(f) => (
                    format!(
                        "stands for the {} files there now; open the manifest again when there are others",
                        f.len()
                    ),
                    f.len(),
                ),
            };
            let (kind, count) = match count {
                0 => ("pattern_empty", String::new()),
                n => ("pattern_files", n.to_string()),
            };
            self.note(
                kind,
                format!("entity `{name}`: the partition pattern `{pattern}` {said}"),
                &[("entity", name), ("pattern", pattern), ("count", &count)],
            );
            out.extend(files.unwrap_or_default());
        }
        out
    }

    fn relationship(&mut self, r: &Value, base: &Path) {
        if let Some(o) = r.as_object() {
            self.unread.object(
                "relationships[]",
                o,
                &[
                    "name",
                    "fromEntity",
                    "fromEntityAttribute",
                    "toEntity",
                    "toEntityAttribute",
                ],
            );
        }
        let end = |entity: &str, attribute: &str| {
            let path = text(r, entity)?;
            let known = self.by_path.get(&key(path, base)).map(String::as_str);
            let name = known.or_else(|| path.rsplit('/').next())?;
            Some(json!({"entityName": name, "attributeName": text(r, attribute)?}))
        };
        let one = json!({
            "$type": "SingleKeyRelationship",
            "fromAttribute": end("fromEntity", "fromEntityAttribute"),
            "toAttribute": end("toEntity", "toEntityAttribute"),
        });
        // two manifests may hold the same one
        if self.relationships.len() < MAX_OBJECTS && !self.relationships.contains(&one) {
            self.relationships.push(one);
        }
    }
}

/// What an entity is known by: its path under the first manifest's folder, or the text written.
fn key(path: &str, base: &Path) -> String {
    inside(path, base).map_or_else(|| path.to_string(), |p| p.display().to_string())
}
