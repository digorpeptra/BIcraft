//! The manifest of a Common Data Model folder (`*.manifest.cdm.json`) and the schema documents it
//! names, turned into the shape of a `model.json`, which [`crate::cdm`] reads.
//!
//! Role: convert model (import-mode)
//!
//! Source: Microsoft Learn, "The Common Data Model Manifest object" and the object model's
//! `CdmDataFormat` (docs/formats/import-sources.md). Schema documents are read from the
//! manifest's own folder only: a path into another storage, or out of the folder, is not followed.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use serde_json::{Value, json};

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

fn text<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map_or(&[][..], Vec::as_slice)
}

/// Whether `v` is a manifest, not a `model.json`.
pub(crate) fn is_manifest(v: &Value) -> bool {
    v.get("manifestName").is_some()
        || list(v, "entities")
            .iter()
            .any(|e| e.get("entityName").is_some() && e.get("name").is_none())
}

/// A corpus path of the manifest's own storage as a path under its folder; `None`: another
/// storage's (`adls:/…`), an absolute one, or one that leaves the folder.
pub(crate) fn inside(path: &str) -> Option<PathBuf> {
    let p = path
        .strip_prefix("local:")
        .unwrap_or(path)
        .trim_start_matches('/');
    if p.is_empty() || p.contains([':', '\\', '\0']) {
        return None;
    }
    let p = PathBuf::from(p);
    p.components()
        .all(|c| matches!(c, Component::Normal(_)))
        .then_some(p)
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

/// A partition of a manifest as one of a `model.json`; `None` when its file is not in the folder.
fn partition(p: &Value, folder: &Path, unread: &mut Unread) -> Option<Value> {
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
    } else if let Some(rel) = inside(location) {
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

/// The `model.json` manifest `v` stands for. `folder`: where it is; `load` reads a schema
/// document by its path under the folder.
pub(crate) fn convert(
    v: &Value,
    folder: &Path,
    load: &mut dyn FnMut(&Path) -> Result<Value, String>,
) -> Result<Converted, String> {
    let entities = list(v, "entities");
    if entities.len() > MAX_OBJECTS {
        return Err(format!("the manifest: more than {MAX_OBJECTS} entities"));
    }
    let mut unread = Unread::default();
    let mut notes = Vec::new();
    if let Some(o) = v.as_object() {
        unread.object(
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
                "lastFileStatusCheckTime",
                "lastFileModifiedTime",
                "lastChildFileModifiedTime",
            ],
        );
    }
    let mut out = Vec::new();
    let mut elsewhere = Vec::new();
    // the entities by the path relationships name them with
    let mut by_path: HashMap<&str, &str> = HashMap::new();
    for e in entities {
        let Some(name) = text(e, "entityName") else {
            unread.add("entities[] without a name");
            continue;
        };
        let path = text(e, "entityPath")
            .or_else(|| text(e, "entitySchema"))
            .unwrap_or_default();
        by_path.insert(path, name);
        if path.contains(".manifest.cdm.json/")
            || text(e, "type").is_some_and(|t| t.eq_ignore_ascii_case("ReferencedEntity"))
        {
            let source = path.rsplit('/').next().unwrap_or(name);
            elsewhere.push(json!({"id": path, "location": path}));
            out.push(json!({"$type": "ReferenceEntity", "name": name, "source": source, "modelId": path}));
            continue;
        }
        if let Some(o) = e.as_object() {
            unread.object(
                "entities[]",
                o,
                &[
                    "type",
                    "entityName",
                    "entityPath",
                    "entitySchema",
                    "explanation",
                    "dataPartitions",
                    "lastFileStatusCheckTime",
                    "lastFileModifiedTime",
                    "lastChildFileModifiedTime",
                ],
            );
        }
        let mut cols = Vec::new();
        let document = path
            .split_once(DOCUMENT)
            .and_then(|(file, entity)| Some((inside(&format!("{file}.cdm.json"))?, entity)));
        let schema = match &document {
            Some((file, entity)) => load(file).map(|d| (d, *entity)),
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
                        unread.add("schema: extendsEntity");
                    }
                    attributes(list(d, "hasAttributes"), &mut cols, &mut unread, 0);
                }
            }
            Err(why) => notes.push(Note::new(
                "no_schema",
                format!("entity `{name}`: its schema document `{path}` is not read ({why}): its table has no columns"),
                &[("entity", name), ("document", path)],
            )),
        }
        let partitions: Vec<Value> = list(e, "dataPartitions")
            .iter()
            .take(MAX_OBJECTS)
            .filter_map(|p| partition(p, folder, &mut unread))
            .collect();
        let mut one =
            json!({"$type": "LocalEntity", "name": name, "attributes": cols, "partitions": partitions});
        if let Some(d) = text(e, "explanation") {
            one["description"] = json!(d);
        }
        out.push(one);
    }
    let end = |r: &Value, entity: &str, attribute: &str| {
        let path = text(r, entity)?;
        let name = by_path.get(path).copied().or_else(|| path.rsplit('/').next())?;
        Some(json!({"entityName": name, "attributeName": text(r, attribute)?}))
    };
    let mut relationships = Vec::new();
    for r in list(v, "relationships").iter().take(MAX_OBJECTS) {
        if let Some(o) = r.as_object() {
            unread.object(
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
        relationships.push(json!({
            "$type": "SingleKeyRelationship",
            "fromAttribute": end(r, "fromEntity", "fromEntityAttribute"),
            "toAttribute": end(r, "toEntity", "toEntityAttribute"),
        }));
    }
    let mut model = json!({"entities": out, "relationships": relationships, "referenceModels": elsewhere});
    for (k, from) in [("name", "manifestName"), ("description", "explanation")] {
        if let Some(t) = text(v, from) {
            model[k] = json!(t);
        }
    }
    Ok(Converted { model, notes, unread })
}
