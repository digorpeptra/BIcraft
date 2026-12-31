//! The `model.json` of a Common Data Model folder (a dataflow's output): its entities as tables
//! with typed columns, each read from its partitions' CSV files or by the query the dataflow
//! keeps in `pbi:mashup`, and its relationships. A manifest (`cdm_manifest.rs`) is read as one.
//!
//! Role: import model (import-mode)
//!
//! Source: Microsoft Learn, "The metadata file (model.json) for the Common Data Model"
//! (docs/formats/import-sources.md). Every documented field is read; one the model has no place
//! for is returned in `about` or listed as not used (`unread.rs`).

use std::collections::{HashMap, HashSet};
use std::path::Path;

use bicraft_model::{Annotation, Column, DataType, Relationship};
use serde_json::{Map, Value, json};

use crate::pbids::lit;
use crate::readers::{
    Imported, Kind, MAX_OBJECTS, Meta, Note, add_mashup, m_table, new_model, parse_json, query_settings,
};
use crate::unread::Unread;

/// The model type of an attribute's `dataType` ("Data types").
fn data_type(t: &str) -> DataType {
    match t.to_ascii_lowercase().as_str() {
        "int64" | "integer" | "int32" => DataType::Int64,
        "double" => DataType::Double,
        "decimal" => DataType::Decimal,
        "datetime" | "datetimeoffset" | "date" | "time" => DataType::DateTime,
        "boolean" => DataType::Boolean,
        // string, guid, json, unclassified
        _ => DataType::String,
    }
}

/// The M type a CSV text of this `dataType` is converted to; `None` for text.
fn m_type(t: &str) -> Option<&'static str> {
    Some(match t.to_ascii_lowercase().as_str() {
        "int64" | "integer" | "int32" => "Int64.Type",
        "double" => "type number",
        "decimal" => "Currency.Type",
        "datetime" => "type datetime",
        "datetimeoffset" => "type datetimezone",
        "date" => "type date",
        "time" => "type time",
        "boolean" => "type logical",
        _ => return None,
    })
}

pub(crate) fn text<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

pub(crate) fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map_or(&[][..], Vec::as_slice)
}

/// The `annotations` (name and value) of a model, entity or attribute.
fn annotations(v: &Value, at: &str, unread: &mut Unread) -> Vec<Annotation> {
    let mut out = Vec::new();
    for a in list(v, "annotations").iter().take(MAX_OBJECTS) {
        if let Some(o) = a.as_object() {
            unread.object(&format!("{at}.annotations[]"), o, &["name", "value"]);
        }
        if let Some(name) = text(a, "name") {
            out.push(Annotation {
                name: name.to_string(),
                value: a
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
    }
    out
}

/// An entity as read, before its table is made.
struct Entity<'a> {
    name: &'a str,
    value: &'a Value,
    /// The attributes' names and `dataType`s, in file order (the CSV columns).
    attributes: Vec<(&'a str, &'a str)>,
}

pub(crate) fn read(name: &str, bytes: &[u8]) -> Result<Imported, String> {
    read_value(name, &parse_json(bytes, "model.json")?)
}

/// Reads a manifest `v` in `folder` (`cdm_manifest.rs`), what it names there through `lake`.
pub(crate) fn read_manifest(
    name: &str,
    v: &Value,
    folder: &Path,
    lake: &mut dyn crate::cdm_manifest::Lake,
) -> Result<Imported, String> {
    let made = crate::cdm_manifest::convert(v, folder, lake)?;
    let mut out = read_value(name, &made.model)?;
    let rest = std::mem::replace(&mut out.notes, made.notes);
    out.notes.extend(rest);
    out.unread.append(made.unread);
    Ok(out)
}

fn read_value(name: &str, v: &Value) -> Result<Imported, String> {
    let model_name = text(v, "name").filter(|n| !n.trim().is_empty()).unwrap_or(name);
    let culture = text(v, "culture");
    let mut out = Imported::new(Kind::Cdm, new_model(model_name, culture));
    out.model.description = text(v, "description").map(str::to_string);
    out.model
        .annotations
        .extend(annotations(v, "model", &mut out.unread));
    for k in ["application", "version", "modifiedTime"] {
        if let Some(x) = text(v, k) {
            out.about.insert(k.into(), json!(x));
        }
    }
    if v.get("isHidden").and_then(Value::as_bool) == Some(true) {
        out.about.insert("isHidden".into(), json!(true));
        out.notes.push(Note::new(
            "hidden_folder",
            "the folder says it is hidden: not meant for other applications",
            &[],
        ));
    }
    if let Some(o) = v.as_object() {
        out.unread.object(
            "",
            o,
            &[
                "name",
                "description",
                "culture",
                "annotations",
                "application",
                "version",
                "modifiedTime",
                "isHidden",
                "entities",
                "relationships",
                "referenceModels",
                "pbi:mashup",
            ],
        );
    }
    let entities = v
        .get("entities")
        .and_then(Value::as_array)
        .ok_or("model.json: `entities` is not a list")?;
    if entities.len() > MAX_OBJECTS {
        return Err(format!("model.json: more than {MAX_OBJECTS} entities"));
    }
    let mashup = v.get("pbi:mashup");
    let document = mashup.and_then(|m| m.get("document")).and_then(Value::as_str);
    let references = references(v, &mut out.unread);

    // each entity's columns, by entity name
    let mut columns: HashMap<String, Vec<Column>> = HashMap::new();
    let mut local: Vec<Entity<'_>> = Vec::new();
    let mut elsewhere: Vec<&Value> = Vec::new();
    for e in entities {
        let Some(ename) = text(e, "name") else {
            out.unread.add("entities[] without a name");
            continue;
        };
        if text(e, "$type").is_some_and(|t| t.eq_ignore_ascii_case("ReferenceEntity")) {
            elsewhere.push(e);
            continue;
        }
        if let Some(o) = e.as_object() {
            out.unread.object(
                "entities[]",
                o,
                &[
                    "$type",
                    "name",
                    "description",
                    "annotations",
                    "isHidden",
                    "attributes",
                    "partitions",
                ],
            );
        }
        let mut attributes = Vec::new();
        let mut cols = Vec::new();
        for a in list(e, "attributes").iter().take(MAX_OBJECTS) {
            let Some(cname) = text(a, "name") else {
                out.unread.add("entities[].attributes[] without a name");
                continue;
            };
            if let Some(o) = a.as_object() {
                out.unread.object(
                    "entities[].attributes[]",
                    o,
                    &["name", "description", "dataType", "annotations"],
                );
            }
            let ty = text(a, "dataType").unwrap_or("string");
            attributes.push((cname, ty));
            let mut c = Column {
                name: cname.to_string(),
                data_type: data_type(ty),
                source_column: Some(cname.to_string()),
                lineage_tag: Some(crate::edit::new_guid()),
                description: text(a, "description").map(str::to_string),
                annotations: annotations(a, "entities[].attributes[]", &mut out.unread),
                ..Default::default()
            };
            crate::desktop_defaults::new_column(&mut c, false, None);
            cols.push(c);
        }
        columns.insert(ename.to_lowercase(), cols);
        local.push(Entity {
            name: ename,
            value: e,
            attributes,
        });
    }

    let mut from_document: HashSet<String> = HashSet::new();
    if let (Some(doc), Some(mashup)) = (document, mashup) {
        let mut meta = Meta::from_doc(mashup);
        // every entity loads; the document's other queries follow their metadata
        meta.load_all(local.iter().map(|e| e.name));
        add_mashup(&mut out, doc, &meta, &columns)?;
        query_settings(&mut out, mashup, "pbi:mashup", &meta);
        from_document.extend(out.model.tables.iter().map(|t| t.name.to_lowercase()));
    } else if let Some(o) = mashup.and_then(Value::as_object) {
        out.unread.object("pbi:mashup", o, &[]);
    }
    for e in &local {
        // an entity the document does not define is read from its files
        if !from_document.contains(&e.name.to_lowercase()) {
            let cols = columns.remove(&e.name.to_lowercase()).unwrap_or_default();
            let m = partitions_query(e, culture, &mut out);
            m_table(&mut out.model, e.name, &m, "import", cols);
        }
        let notes = annotations(e.value, "entities[]", &mut out.unread);
        if let Some(t) = out
            .model
            .tables
            .iter_mut()
            .find(|t| t.name.eq_ignore_ascii_case(e.name))
        {
            if let Some(d) = text(e.value, "description") {
                t.description = Some(d.to_string());
            }
            t.is_hidden |= e.value.get("isHidden").and_then(Value::as_bool) == Some(true);
            t.annotations.extend(notes);
        }
    }
    for e in elsewhere {
        let ename = text(e, "name").unwrap_or_default();
        if from_document.contains(&ename.to_lowercase()) {
            continue;
        }
        let source = text(e, "source").unwrap_or(ename);
        let place = text(e, "modelId")
            .and_then(|id| references.get(id.trim()))
            .map_or_else(
                || "a model.json this file does not locate".to_string(),
                |l| format!("the model.json at {l}"),
            );
        out.notes.push(Note::new(
            "reference_entity",
            format!("entity `{ename}` is left out: it refers to entity `{source}` of {place} (open that file, then objects.import)"),
            &[("entity", ename), ("source", source)],
        ));
        out.unread.add("entities[] of type ReferenceEntity");
    }
    relationships(v, &mut out);
    Ok(out)
}

/// The locations of the referenced models, by id.
fn references(v: &Value, unread: &mut Unread) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for r in list(v, "referenceModels").iter().take(MAX_OBJECTS) {
        if let Some(o) = r.as_object() {
            unread.object("referenceModels[]", o, &["id", "location"]);
        }
        if let (Some(id), Some(l)) = (text(r, "id"), text(r, "location")) {
            // the published sample ends its id with a space
            out.insert(id.trim().to_string(), l.to_string());
        }
    }
    out
}

/// The schemes of a partition's location that is read as an address.
const WEB_SCHEMES: &[&str] = &[
    "http://",
    "https://",
    "ftp://",
    "sftp://",
    "abfss://",
    "abfs://",
    "wasbs://",
    "wasb://",
    "adl://",
    "jdbc:",
    "file://",
    "powerbi://",
    "asazure://",
    "s3://",
    "gs://",
];

/// Whether `location` is read as an address, not as a file. What a redaction takes for one
/// ([`crate::redact_find::is_url`]) is wider: any scheme.
fn is_web(location: &str) -> bool {
    let l = location.trim_start().to_ascii_lowercase();
    crate::redact_find::is_url(location) && WEB_SCHEMES.iter().any(|s| l.starts_with(s))
}

/// The query of an entity from its partitions: each CSV file with the entity's attributes as
/// its columns, then all of them one after the other.
fn partitions_query(e: &Entity<'_>, culture: Option<&str>, out: &mut Imported) -> String {
    let names: Vec<String> = e.attributes.iter().map(|(n, _)| lit(n)).collect();
    let names = names.join(", ");
    let mut files = Vec::new();
    for p in list(e.value, "partitions").iter().take(MAX_OBJECTS) {
        if let Some(o) = p.as_object() {
            // a partition's name, description and refresh time describe one file of the table
            out.unread.object(
                "entities[].partitions[]",
                o,
                &[
                    "name",
                    "description",
                    "refreshTime",
                    "location",
                    "fileFormatSettings",
                ],
            );
        }
        let Some(location) = text(p, "location") else {
            continue;
        };
        let empty = Value::Null;
        let f = p.get("fileFormatSettings").unwrap_or(&empty);
        if let Some(o) = f.as_object() {
            out.unread.object(
                "entities[].partitions[].fileFormatSettings",
                o,
                &[
                    "$type",
                    "columnHeaders",
                    "delimiter",
                    "quoteStyle",
                    "csvStyle",
                    "encoding",
                ],
            );
        }
        // a manifest's partition may be a file of its folder
        let read = if is_web(location) {
            "Web.Contents"
        } else {
            "File.Contents"
        };
        if text(f, "$type") == Some("ParquetFormatSettings") {
            files.push(format!("Parquet.Document({read}({}))", lit(location)));
            continue;
        }
        if let Some(t) = text(f, "$type").filter(|t| !t.eq_ignore_ascii_case("CsvFormatSettings")) {
            let format: String = t.chars().take(100).collect();
            out.notes.push(Note::new(
                "file_format",
                format!(
                    "entity `{}`: file format `{format}` is read as CSV, the only format described",
                    e.name
                ),
                &[("entity", e.name), ("format", &format)],
            ));
        }
        let encoding = match text(f, "encoding").map(str::to_ascii_lowercase).as_deref() {
            None | Some("utf-8" | "utf8") => 65001,
            Some("utf-16" | "utf-16le" | "unicode") => 1200,
            Some("windows-1252") => 1252,
            Some("iso-8859-1") => 28591,
            Some(_) => {
                out.unread
                    .add("entities[].partitions[].fileFormatSettings.encoding (UTF-8 is taken)");
                65001
            }
        };
        let quotes = if text(f, "quoteStyle").is_some_and(|q| q.eq_ignore_ascii_case("QuoteStyle.None")) {
            "QuoteStyle.None"
        } else {
            "QuoteStyle.Csv"
        };
        // `CsvStyle.QuoteAlways`, the default, says how the file was written: the same text reads
        // the same way without it
        let mut m = format!(
            "Csv.Document({read}({}), [Delimiter = {}, Columns = {{{names}}}, Encoding = {encoding}, QuoteStyle = {quotes}])",
            lit(location),
            lit(text(f, "delimiter").unwrap_or(",")),
        );
        if f.get("columnHeaders").and_then(Value::as_bool) == Some(true) {
            m = format!("Table.Skip({m}, 1)");
        }
        files.push(m);
    }
    let source = match files.as_slice() {
        [] => {
            out.notes.push(Note::new(
                "no_data",
                format!(
                    "entity `{}` has no query and no partition location: its table is empty",
                    e.name
                ),
                &[("entity", e.name)],
            ));
            return format!("#table({{{names}}}, {{}})");
        }
        [one] => one.clone(),
        many => format!("Table.Combine({{\n        {}\n    }})", many.join(",\n        ")),
    };
    let types: Vec<String> = e
        .attributes
        .iter()
        .filter_map(|(n, t)| Some(format!("{{{}, {}}}", lit(n), m_type(t)?)))
        .collect();
    if types.is_empty() {
        return format!("let\n    Source = {source}\nin\n    Source");
    }
    // a culture that is not set means the formats of the specification, which en-US reads
    format!(
        "let\n    Source = {source},\n    Typed = Table.TransformColumnTypes(Source, {{{}}}, {})\nin\n    Typed",
        types.join(", "),
        lit(culture.unwrap_or("en-US"))
    )
}

/// The `SingleKeyRelationship`s between the entities read.
fn relationships(v: &Value, out: &mut Imported) {
    let end = |r: &Value, k: &str| -> Option<(String, String)> {
        let a = r.get(k)?;
        Some((
            text(a, "entityName")?.to_string(),
            text(a, "attributeName")?.to_string(),
        ))
    };
    for r in list(v, "relationships").iter().take(MAX_OBJECTS) {
        if let Some(o) = r.as_object() {
            out.unread.object(
                "relationships[]",
                o,
                &["$type", "fromAttribute", "toAttribute", "name", "description"],
            );
        }
        let (Some((ft, fc)), Some((tt, tc))) = (end(r, "fromAttribute"), end(r, "toAttribute")) else {
            out.unread.add("relationships[] without its two attributes");
            continue;
        };
        let has = |t: &str, c: &str| out.model.table(t).is_some_and(|t| t.column(c).is_some());
        if !has(&ft, &fc) || !has(&tt, &tc) {
            out.notes.push(Note::new(
                "relationship",
                format!("relationship {ft}[{fc}] → {tt}[{tc}] left out: a column is missing"),
                &[("from", &format!("{ft}[{fc}]")), ("to", &format!("{tt}[{tc}]"))],
            ));
            continue;
        }
        out.model.relationships.push(Relationship {
            name: crate::edit::new_guid(),
            from_table: ft,
            from_column: fc,
            to_table: tt,
            to_column: tc,
            is_active: true,
            ..Default::default()
        });
    }
}

/// The folder a Common Data Model folder's or a Dataflow's definition is read from: the file
/// `file.open` reads when it is given a folder that holds one and no Power BI project.
pub(crate) fn definition_in(folder: &Path) -> Option<std::path::PathBuf> {
    ["model.json", "default.manifest.cdm.json", "queryMetadata.json"]
        .iter()
        .map(|n| folder.join(n))
        .find(|p| p.is_file())
}

/// `about` with nothing in it is left out of a result.
pub(crate) fn about_json(about: &Map<String, Value>) -> Option<Value> {
    (!about.is_empty()).then(|| Value::Object(about.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a redaction takes for an address does not change how a partition's file is read.
    #[test]
    fn only_known_schemes_are_read_as_addresses() {
        let read = |location: &str| {
            let v = json!({"name": "M", "entities": [{"$type": "LocalEntity", "name": "E",
                "attributes": [{"name": "A", "dataType": "string"}],
                "partitions": [{"name": "p", "location": location}]}]});
            let out = read_value("M", &v).unwrap();
            out.model.tables[0].partitions[0].expression.clone().unwrap()
        };
        assert!(read("https://lake.example/e.csv").contains("Web.Contents(\"https://"));
        for file in ["hdfs://lake.example/e.csv", "folder/e.csv"] {
            let m = read(file);
            assert!(m.contains("File.Contents(") && !m.contains("Web."), "{m}");
        }
    }
}
