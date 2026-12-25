//! `<Name>.SemanticModel/.pbi/editorSettings.json`: the semantic model's editor settings, a
//! JSON object of booleans under Microsoft's published schema `item/semanticModel/editorSettings`
//! 1.0.0 (vendored under `schemas/` for this module's tests; docs/formats/pbip.md). This module
//! moves the file's text and names the properties BIcraft sets; the engine edits the object.
//!
//! Role: parse json pbip

use bicraft_env::changes::Changes;

use crate::extras::{check_json, read_text};
use crate::save::write_all;
use crate::{Error, Project};

/// The file, relative to the semantic model folder.
pub const EDITOR_SETTINGS: &str = ".pbi/editorSettings.json";
/// The `$schema` of a file BIcraft starts.
pub const EDITOR_SETTINGS_SCHEMA: &str =
    "https://developer.microsoft.com/json-schemas/fabric/item/semanticModel/editorSettings/1.0.0/schema.json";
/// File › Options › Data load's relationship options: import from sources on first load, update or
/// delete on refresh, autodetect after data is loaded.
pub const RELATIONSHIP_OPTIONS: [&str; 3] = [
    "relationshipImportEnabled",
    "relationshipRefreshEnabled",
    "autodetectRelationships",
];

/// The project's `.pbi/editorSettings.json` text, or `None` when it has none.
pub fn read_editor_settings(project: &Project) -> Result<Option<String>, Error> {
    let Some(path) = project
        .semantic_model
        .as_ref()
        .map(|d| d.join(EDITOR_SETTINGS))
        .filter(|p| p.is_file())
    else {
        return Ok(None);
    };
    read_text(&path).map(Some)
}

/// Writes `text` (a JSON object) as the project's `.pbi/editorSettings.json`, UTF-8 without BOM.
pub fn write_editor_settings(project: &Project, text: &str) -> Result<(), Error> {
    let mut c = Changes::new();
    plan_editor_settings(project, text, &mut c)?;
    write_all(project, c)
}

pub(crate) fn plan_editor_settings(project: &Project, text: &str, c: &mut Changes) -> Result<(), Error> {
    let dir = project
        .semantic_model
        .as_ref()
        .ok_or_else(|| Error::NoModel(project.root.clone()))?;
    let path = dir.join(EDITOR_SETTINGS);
    check_json(&path, text)?;
    c.write(path, text.strip_prefix('\u{feff}').unwrap_or(text).into());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn the_names_bicraft_writes_are_the_schemas() {
        let schema: Value =
            serde_json::from_str(include_str!("../schemas/editorSettings/1.0.0/schema.json")).unwrap();
        assert_eq!(schema["$id"], EDITOR_SETTINGS_SCHEMA);
        let pattern = schema["properties"]["$schema"]["pattern"].as_str().unwrap();
        let re = bicraft_pbir::Regex::new(pattern).unwrap();
        assert!(re.is_match(EDITOR_SETTINGS_SCHEMA));
        for name in RELATIONSHIP_OPTIONS {
            assert_eq!(schema["properties"][name]["type"], "boolean", "{name}");
        }
    }
}
