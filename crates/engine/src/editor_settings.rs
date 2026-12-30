//! The model's editor settings: a PBIP's `<Name>.SemanticModel/.pbi/editorSettings.json`
//! (Microsoft's schema `item/semanticModel/editorSettings` 1.0.0) or a PBIX's `Settings` part,
//! whose relationship options File › Options › Data load shows (G106, docs/formats/pbip.md
//! "Editor settings").
//!
//! Role: edit json relationship pbip
//!
//! `file.open` keeps the file's text as it is in [`Session::editor_settings`]: the project's
//! `editorSettings.json`, or the package's `Settings` part (JSON whose options sit under
//! `QueriesSettings` and `ReportSettings`). `model.set` changes one of its relationship options
//! there, in the file's own form (unknown properties are kept, in their order), undone with the
//! model. A save over the file writes the text only when it differs from the file's, so a file
//! nothing changed keeps its bytes; a save as a new project writes the session's text, a PBIX's
//! turned into the project's form. A project file BIcraft starts holds Desktop's defaults, since
//! Desktop reads a property missing from an existing file as off.
//!
//! Applied by `model.refresh` on a project or a PBIX: `relationshipImportEnabled` (the sources'
//! foreign keys among the tables it loads for the first time become relationships) and
//! `relationshipRefreshEnabled` (the relationships imported so follow their keys), both in
//! `relationship_source.rs`. `autodetectRelationships` is applied where Desktop applies it, by
//! the commands that load new tables (Get data's Load, Close & Apply; [`autodetect_after_load`]),
//! never by a refresh.

use serde_json::{Map, Value, json};

use crate::diagram_layout::Beside;
use crate::{Session, Source};

/// Largest text read or kept.
const MAX_BYTES: usize = 1024 * 1024;

/// The relationship options: `model.set` parameter and the file's property, in the order of
/// [`bicraft_pbip::RELATIONSHIP_OPTIONS`].
pub(crate) const OPTIONS: [(&str, &str); 3] = [
    ("relationship_import", bicraft_pbip::RELATIONSHIP_OPTIONS[0]),
    ("relationship_refresh", bicraft_pbip::RELATIONSHIP_OPTIONS[1]),
    ("autodetect_relationships", bicraft_pbip::RELATIONSHIP_OPTIONS[2]),
];
/// Import relationships from data sources on first load.
pub(crate) const IMPORT: &str = bicraft_pbip::RELATIONSHIP_OPTIONS[0];
/// Update or delete relationships when refreshing data.
pub(crate) const REFRESH: &str = bicraft_pbip::RELATIONSHIP_OPTIONS[1];
/// Parallel loading of tables: off for "One" (the model's `maxParallelismPerRefresh` 1), as
/// Desktop 2.160 writes it (docs/formats/pbip.md).
pub(crate) const PARALLEL: &str = "parallelQueryLoading";
/// The option autodetect after load reads.
const AUTODETECT: &str = bicraft_pbip::RELATIONSHIP_OPTIONS[2];

/// The package part holding a PBIX's settings.
const PART: &str = "Settings";

/// Where a PBIX's `Settings` part keeps each project property: (property, section, key, value
/// Desktop 2.160 reads when the key is missing; type detection not observed, Desktop's default).
/// Observed in docs/formats/pbip.md.
const PACKAGE: [(&str, &str, &str, bool); 5] = [
    (
        bicraft_pbip::RELATIONSHIP_OPTIONS[0],
        "QueriesSettings",
        "RelationshipImportEnabled",
        false,
    ),
    (
        bicraft_pbip::RELATIONSHIP_OPTIONS[1],
        "QueriesSettings",
        "RelationshipRefreshEnabled",
        false,
    ),
    (
        bicraft_pbip::RELATIONSHIP_OPTIONS[2],
        "ReportSettings",
        "IsRelationshipAutodetectionEnabled",
        true,
    ),
    (
        "typeDetectionEnabled",
        "QueriesSettings",
        "TypeDetectionEnabled",
        true,
    ),
    (PARALLEL, "ReportSettings", "IsParallelQueryLoadingEnabled", true),
];

/// The properties of a project file BIcraft starts, as Desktop 2.160 writes a new one (Desktop
/// reads a property missing from an existing file as off, so a file holding only the option
/// changed would turn type detection and parallel loading off). Relationship refresh is off.
const PROJECT_DEFAULTS: [&str; 4] = [
    bicraft_pbip::RELATIONSHIP_OPTIONS[2],
    PARALLEL,
    "typeDetectionEnabled",
    bicraft_pbip::RELATIONSHIP_OPTIONS[0],
];

/// The open file's own text (`None`: it has none, or it is neither a project nor a package).
fn source_text(s: &Session) -> Result<Option<String>, String> {
    let text = match &s.source {
        Some(Source::Project { project, .. }) => {
            bicraft_pbip::read_editor_settings(project).map_err(|e| e.to_string())?
        }
        Some(Source::Package { package, .. }) => match package.get(PART) {
            Some(part) if part.data.len() > MAX_BYTES.saturating_mul(2) => {
                return Err(too_large());
            }
            Some(part) => Some(
                bicraft_opc::decode_text(&part.name, &part.data)
                    .map_err(|e| e.to_string())?
                    .0,
            ),
            None => None,
        },
        _ => None,
    };
    match text {
        Some(t) if t.len() > MAX_BYTES => Err(too_large()),
        t => Ok(t),
    }
}

fn too_large() -> String {
    format!("the editor settings are larger than {} KiB", MAX_BYTES / 1024)
}

/// What a save as `model.bim` leaves behind: the settings the user set since the file was opened, or `None`.
pub(crate) fn lost_in_bim(s: &Session) -> Option<String> {
    matches!(to_write(s), Beside::Write(_)).then(|| {
        "a model.bim holds no data-load options (relationships imported from the sources, updated on refresh, \
         detected after load; parallel loading): those set are not saved"
            .to_string()
    })
}

/// The settings `file.open` puts in the session: the file's, when it can be read.
pub(crate) fn at_open(s: &Session) -> Option<String> {
    source_text(s).ok().flatten()
}

/// What a save over the open file does with its settings.
pub(crate) fn to_write(s: &Session) -> Beside {
    let file = source_text(s).ok().flatten();
    Beside::of(s.editor_settings.as_deref(), file.as_deref())
}

/// Writes the settings a save writes (`to_write`) into `package`, built from the open PBIX, as
/// its `Settings` part (its name's case, encoding and compression kept; new: UTF-16LE, as
/// Desktop writes it). Of a project-form text (undone past a conversion) only the options go there.
pub(crate) fn put_in_package(s: &Session, package: &mut bicraft_opc::Package) -> Result<(), String> {
    let text = match to_write(s) {
        Beside::Write(t) => t,
        Beside::Remove => {
            package.parts.retain(|p| !p.name.eq_ignore_ascii_case(PART));
            return Ok(());
        }
        Beside::Keep => return Ok(()),
    };
    if is_package_form(&parse(&text)?) {
        put_part(&text, package);
        return Ok(());
    }
    carry_into(&text, package)
}

/// Sets the options of the settings `text`, in either form, in the `Settings` part of `package`, which keeps
/// what else it holds. One that `text` does not hold is what Desktop reads then: off in a project's file, its
/// default in a PBIX's part.
pub(crate) fn carry_into(text: &str, package: &mut bicraft_opc::Package) -> Result<(), String> {
    let from = parse(text)?;
    let held = package
        .get(PART)
        .and_then(|p| parse(&bicraft_opc::decode_text(&p.name, &p.data).ok()?.0).ok());
    let mut to = held.unwrap_or_default();
    let mut changed = false;
    for (property, _, _, absent) in PACKAGE {
        let read = lookup(&from, property).unwrap_or(is_package_form(&from) && absent);
        if lookup_part(&to, property).unwrap_or(absent) != read {
            changed |= set(&mut to, true, property, read)?;
        }
    }
    if changed {
        let text = serde_json::to_string(&Value::Object(to)).map_err(|e| e.to_string())?;
        put_part(&text, package);
    }
    Ok(())
}

fn put_part(text: &str, package: &mut bicraft_opc::Package) {
    let (name, encoding, stored) = match package.get(PART) {
        Some(p) => (
            p.name.clone(),
            bicraft_opc::decode_text(&p.name, &p.data).map_or(bicraft_opc::Encoding::Utf16Le, |d| d.1),
            p.stored,
        ),
        None => (PART.to_string(), bicraft_opc::Encoding::Utf16Le, false),
    };
    package.put(&name, bicraft_opc::encode_text(text, encoding), stored);
}

/// The session's settings in a project's form, for a save as a new project: a PBIX's `Settings`
/// becomes Desktop's project file with each option the package holds (a missing key read as
/// Desktop reads it); a project's text is kept as it is.
pub(crate) fn for_project(text: &str) -> Result<String, String> {
    let o = parse(text)?;
    if !is_package_form(&o) {
        return Ok(text.to_string());
    }
    let mut out = Map::new();
    out.insert("$schema".into(), json!(bicraft_pbip::EDITOR_SETTINGS_SCHEMA));
    for (property, section, key, absent) in PACKAGE {
        let v = o
            .get(section)
            .and_then(|x| x.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(absent);
        out.insert(property.into(), Value::Bool(v));
    }
    serde_json::to_string_pretty(&Value::Object(out)).map_err(|e| e.to_string())
}

/// `text` as a JSON object.
fn parse(text: &str) -> Result<Map<String, Value>, String> {
    match serde_json::from_str::<Value>(text.strip_prefix('\u{feff}').unwrap_or(text)) {
        Ok(Value::Object(o)) => Ok(o),
        Ok(_) => Err("the editor settings are not a JSON object".into()),
        Err(e) => Err(format!("the editor settings: {e}")),
    }
}

/// Whether `o` is a PBIX's `Settings` (its options in sections) rather than a project's file.
fn is_package_form(o: &Map<String, Value>) -> bool {
    o.contains_key("QueriesSettings") || o.contains_key("ReportSettings")
}

/// One property's value in either form (`None`: not set).
fn lookup(o: &Map<String, Value>, property: &str) -> Option<bool> {
    if is_package_form(o) {
        lookup_part(o, property)
    } else {
        o.get(property)?.as_bool()
    }
}

/// The same in a PBIX's `Settings`.
fn lookup_part(o: &Map<String, Value>, property: &str) -> Option<bool> {
    let (_, section, key, _) = PACKAGE.iter().find(|p| p.0 == property)?;
    o.get(*section)?.get(*key)?.as_bool()
}

/// Sets one property in the given form; returns whether it changed.
fn set(o: &mut Map<String, Value>, package: bool, property: &str, on: bool) -> Result<bool, String> {
    let (target, key) = if package {
        let Some((_, section, key, _)) = PACKAGE.iter().find(|p| p.0 == property) else {
            return Err(format!("a PBIX's Settings part has no place for {property}"));
        };
        let entry = o.entry(*section).or_insert_with(|| Value::Object(Map::new()));
        let Value::Object(target) = entry else {
            return Err(format!("the Settings part's {section} is not a JSON object"));
        };
        (target, *key)
    } else {
        (o, property)
    };
    if target.get(key).and_then(Value::as_bool) == Some(on) {
        return Ok(false);
    }
    target.insert(key.to_string(), Value::Bool(on));
    Ok(true)
}

/// The session's settings as an object (`None`: none, or not an object).
fn object(s: &Session) -> Option<Map<String, Value>> {
    parse(s.editor_settings.as_deref()?).ok()
}

/// One option's value as the file sets it (`None`: not set); the one place a refresh reads them.
pub(crate) fn get(s: &Session, property: &str) -> Option<bool> {
    lookup(&object(s)?, property)
}

/// The relationship options by parameter name (`null`: not set), for results and the snapshot.
pub(crate) fn values(s: &Session) -> Map<String, Value> {
    let o = object(s);
    OPTIONS
        .iter()
        .map(|(param, property)| {
            let v = o.as_ref().and_then(|o| lookup(o, property));
            ((*param).to_string(), json!(v))
        })
        .collect()
}

/// The text after setting `changes` (`(property, value)`), or `None` when every value is already
/// so (the text is left as it is, byte for byte). Without a text: a PBIX's starts empty, any other
/// file's starts as Desktop's new project file.
pub(crate) fn with_changes(s: &Session, changes: &[(&str, bool)]) -> Result<Option<String>, String> {
    let (mut o, created) = match s.editor_settings.as_deref() {
        None if matches!(s.source, Some(Source::Package { .. })) => (Map::new(), true),
        None => {
            let mut o = Map::new();
            o.insert("$schema".into(), json!(bicraft_pbip::EDITOR_SETTINGS_SCHEMA));
            for property in PROJECT_DEFAULTS {
                o.insert(property.into(), Value::Bool(true));
            }
            (o, true)
        }
        Some(text) => (parse(text)?, false),
    };
    let package = matches!(s.source, Some(Source::Package { .. })) || is_package_form(&o);
    let mut changed = created && !changes.is_empty();
    for (property, on) in changes {
        changed |= set(&mut o, package, property, *on)?;
    }
    if !changed {
        return Ok(None);
    }
    let text = if package {
        serde_json::to_string(&Value::Object(o))
    } else {
        serde_json::to_string_pretty(&Value::Object(o))
    }
    .map_err(|e| e.to_string())?;
    if text.len() > MAX_BYTES {
        return Err(format!(
            "the editor settings would be larger than {} KiB",
            MAX_BYTES / 1024
        ));
    }
    Ok(Some(text))
}

/// Whether autodetect after load is on, as Power BI Desktop 2.160 reads the file: the value the
/// file sets; a PBIX's `Settings` part without the key, on (`PACKAGE`); a project file without
/// the property, off; no settings at all (a new model, a project without the file), on, as
/// Desktop starts a new file.
fn autodetect_on(s: &Session) -> bool {
    match object(s) {
        None => true,
        Some(o) => lookup(&o, AUTODETECT).unwrap_or(is_package_form(&o)),
    }
}

/// After Get data's Load (`source.load`) or the Power Query editor's Close & Apply
/// (`query.apply`) added `new_tables` with their data: with autodetect after load on,
/// `relationship.autodetect`'s candidates with one of them at one end are added in the same undo
/// step. Returns the added relationships, or `None` when the option is off or no table is new.
/// Desktop 2.160.1233.0 autodetects at those loads only, never on a refresh
/// (docs/formats/pbip.md, "When Desktop autodetects relationships").
pub(crate) fn autodetect_after_load(s: &mut Session, new_tables: &[String]) -> Result<Option<Value>, String> {
    if new_tables.is_empty() || !autodetect_on(s) {
        return Ok(None);
    }
    crate::relationship_autodetect::apply_for_tables(s, new_tables).map(Some)
}
