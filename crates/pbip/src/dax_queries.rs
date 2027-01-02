//! The DAX query view's tabs in a project (`docs/formats/dax-queries.md`): one
//! `<Name>.SemanticModel/DAXQueries/<tab name>.dax` file per tab, and
//! `DAXQueries/.pbi/daxQueries.json` with the tab order and the tab shown
//! (`{"version": "1.0.0", "tabOrder": [names], "defaultTab": name}`). A project without a semantic
//! model of its own (a report over a published one) has them in its report's folder.
//!
//! The TMDL view's script tabs are kept the same way (`docs/formats/tmdl-view.md`): one
//! `TMDLScripts/<tab name>.tmdl` file per tab and `TMDLScripts/.pbi/tmdlscripts.json`.
//!
//! A tab's text is written as it is (UTF-8 without BOM, its own line endings), so the files are
//! the same bytes on Windows and Linux. Other members of the settings file keep their values.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use bicraft_env::changes::Changes;

use crate::save::write_all;
use crate::{Error, Project, read_capped};

/// The folder, relative to the semantic model folder, or to the report folder of a project without a model.
pub const DAX_QUERIES: &str = "DAXQueries";
/// The settings file, relative to [`DAX_QUERIES`].
pub const DAX_QUERIES_JSON: &str = ".pbi/daxQueries.json";
/// The TMDL view's folder, relative to the semantic model folder.
pub const TMDL_SCRIPTS: &str = "TMDLScripts";
/// Its settings file, relative to [`TMDL_SCRIPTS`] (the name Learn gives it).
pub const TMDL_SCRIPTS_JSON: &str = ".pbi/tmdlscripts.json";
/// The `version` written in a new settings file (the value Desktop-saved projects hold).
const SETTINGS_VERSION: &str = "1.0.0";
/// Most tabs read or written.
pub const MAX_QUERY_TABS: usize = 1000;
/// Largest query file read, and all of them together.
pub const MAX_QUERY_BYTES: u64 = 16 * 1024 * 1024;
const MAX_ALL_QUERY_BYTES: u64 = 64 * 1024 * 1024;
/// Longest tab name (it becomes a file name).
pub const MAX_QUERY_NAME: usize = 200;
/// Longest tab name in bytes: a file name holds 255, its extension and the suffix of the temporary
/// file it is written through included.
const MAX_FILE_BYTES: usize = 230;

/// One tab: its name (the file name without `.dax`) and its text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DaxQuery {
    pub name: String,
    pub text: String,
}

/// The tabs in order and the one shown.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DaxQueries {
    pub tabs: Vec<DaxQuery>,
    pub default_tab: Option<String>,
}

/// The TMDL view's script tabs: the same shape (a name is the file name without `.tmdl`).
pub type TmdlScripts = DaxQueries;

/// Which view's tabs: its folder, settings file and file extension.
struct Kind {
    folder: &'static str,
    settings: &'static str,
    /// With its dot.
    ext: &'static str,
    too_many: &'static str,
    same_name: &'static str,
    /// In the report's folder when the project has no semantic model.
    beside_report: bool,
}

const DAX: Kind = Kind {
    folder: DAX_QUERIES,
    settings: DAX_QUERIES_JSON,
    ext: ".dax",
    too_many: "more than 1000 DAX query files",
    same_name: "two query tabs have this name",
    beside_report: true,
};

const TMDL: Kind = Kind {
    folder: TMDL_SCRIPTS,
    settings: TMDL_SCRIPTS_JSON,
    ext: ".tmdl",
    too_many: "more than 1000 TMDL script files",
    same_name: "two script tabs have this name",
    beside_report: false,
};

/// Why `name` cannot be a tab name: it becomes a file name, so it must be one on Windows,
/// Linux and macOS.
pub fn check_query_name(name: &str) -> Result<(), &'static str> {
    if name.trim().is_empty() {
        return Err("a tab needs a name");
    }
    if name.chars().count() > MAX_QUERY_NAME {
        return Err("a tab name is at most 200 characters");
    }
    if name.len() > MAX_FILE_BYTES {
        return Err("a tab name becomes a file name: this one takes more bytes than a file name holds");
    }
    if name.ends_with(['.', ' '])
        || name.starts_with([' ', '.'])
        || name.chars().any(bicraft_env::names::refused)
        || bicraft_env::files::is_device_name(name)
    {
        return Err(
            "a tab name becomes a file name: no < > : \" / \\ | ? *, no code point \
             without a character, no leading or trailing dot or space, not a reserved name (CON, NUL, COM1…)",
        );
    }
    Ok(())
}

/// Whether two tabs would be written to one file on Windows, Linux or macOS.
pub fn same_tab(a: &str, b: &str) -> bool {
    bicraft_env::names::key(a) == bicraft_env::names::key(b)
}

fn folder(project: &Project, kind: &Kind) -> Option<PathBuf> {
    let report = project.report.as_ref().filter(|_| kind.beside_report);
    let item = project.semantic_model.as_ref().or(report)?;
    Some(item.join(kind.folder))
}

/// Whether the project has a place for the TMDL view's tabs: they are about a model of its own.
pub fn keeps_tmdl_scripts(project: &Project) -> bool {
    folder(project, &TMDL).is_some()
}

/// The tab files (`.dax`, `.tmdl`) directly in the folder: (tab name, path), sorted by name.
fn tab_files(dir: &Path, kind: &Kind) -> Result<Vec<(String, PathBuf)>, Error> {
    let mut out = Vec::new();
    let entries = std::fs::read_dir(dir).map_err(|e| Error::Io(dir.into(), e))?;
    for entry in entries {
        let entry = entry.map_err(|e| Error::Io(dir.into(), e))?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|e| Error::Io(path.clone(), e))?;
        if !file_type.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let Some(stem) = name
            .len()
            .checked_sub(kind.ext.len())
            .filter(|&n| name.get(n..).is_some_and(|e| e.eq_ignore_ascii_case(kind.ext)))
            .and_then(|n| name.get(..n))
        else {
            continue;
        };
        if stem.is_empty() {
            continue;
        }
        if out.len() >= MAX_QUERY_TABS {
            return Err(Error::BadDefinition(dir.into(), kind.too_many));
        }
        out.push((stem.to_string(), path));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// The settings file as a JSON object (`None`: none, or not an object).
fn read_settings(dir: &Path, kind: &Kind) -> Result<Option<Map<String, Value>>, Error> {
    let path = dir.join(kind.settings);
    if !path.is_file() {
        return Ok(None);
    }
    let bytes = read_capped(&path)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_QUERY_BYTES {
        return Err(Error::TooLarge(path));
    }
    let text = bicraft_opc::decode_text(&path.to_string_lossy(), &bytes)
        .map_err(|e| Error::Text(path.clone(), e))?
        .0;
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(m)) => Ok(Some(m)),
        Ok(_) => Ok(None),
        Err(e) => Err(Error::Json(path, e)),
    }
}

/// The project's DAX query tabs, or `None` when it has no `DAXQueries` folder. Tabs follow
/// `tabOrder`; files it does not name come after, by name.
pub fn read_dax_queries(project: &Project) -> Result<Option<DaxQueries>, Error> {
    read_tabs(project, &DAX)
}

/// The project's TMDL script tabs, or `None` when it has no `TMDLScripts` folder; read as
/// [`read_dax_queries`] reads the DAX query tabs.
pub fn read_tmdl_scripts(project: &Project) -> Result<Option<TmdlScripts>, Error> {
    read_tabs(project, &TMDL)
}

fn read_tabs(project: &Project, kind: &Kind) -> Result<Option<DaxQueries>, Error> {
    let Some(dir) = folder(project, kind).filter(|d| d.is_dir()) else {
        return Ok(None);
    };
    let files = tab_files(&dir, kind)?;
    let settings = read_settings(&dir, kind)?.unwrap_or_default();
    let order: Vec<&str> = settings
        .get("tabOrder")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut picked: Vec<&(String, PathBuf)> = Vec::with_capacity(files.len());
    for name in &order {
        if let Some(f) = files.iter().find(|(n, _)| n.eq_ignore_ascii_case(name))
            && !picked.iter().any(|p| std::ptr::eq(*p, f))
        {
            picked.push(f);
        }
    }
    for f in &files {
        if !picked.iter().any(|p| std::ptr::eq(*p, f)) {
            picked.push(f);
        }
    }
    let mut total = 0u64;
    let mut tabs = Vec::with_capacity(picked.len());
    for (name, path) in picked {
        let bytes = read_capped(path)?;
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        total = total.saturating_add(len);
        if len > MAX_QUERY_BYTES || total > MAX_ALL_QUERY_BYTES {
            return Err(Error::TooLarge(path.clone()));
        }
        let text = bicraft_opc::decode_text(&path.to_string_lossy(), &bytes)
            .map_err(|e| Error::Text(path.clone(), e))?
            .0;
        tabs.push(DaxQuery {
            name: name.clone(),
            text,
        });
    }
    let default_tab = settings
        .get("defaultTab")
        .and_then(Value::as_str)
        .and_then(|d| tabs.iter().find(|t| t.name.eq_ignore_ascii_case(d)))
        .map(|t| t.name.clone());
    Ok(Some(DaxQueries { tabs, default_tab }))
}

/// Writes the tabs into the project: one `.dax` file each, the settings file, and removes the
/// `.dax` files of tabs that are gone. Every name is checked before anything is written.
pub fn write_dax_queries(project: &Project, queries: &DaxQueries) -> Result<(), Error> {
    let mut c = Changes::new();
    plan_dax_queries(project, queries, &mut c)?;
    write_all(project, c)
}

pub(crate) fn plan_dax_queries(
    project: &Project,
    queries: &DaxQueries,
    c: &mut Changes,
) -> Result<(), Error> {
    plan_tabs(project, queries, &DAX, c)
}

/// Writes the TMDL script tabs into the project's `TMDLScripts` folder, as
/// [`write_dax_queries`] writes the DAX query tabs (`.tmdl` files, `tmdlscripts.json`).
pub fn write_tmdl_scripts(project: &Project, scripts: &TmdlScripts) -> Result<(), Error> {
    let mut c = Changes::new();
    plan_tmdl_scripts(project, scripts, &mut c)?;
    write_all(project, c)
}

pub(crate) fn plan_tmdl_scripts(
    project: &Project,
    scripts: &TmdlScripts,
    c: &mut Changes,
) -> Result<(), Error> {
    plan_tabs(project, scripts, &TMDL, c)
}

fn plan_tabs(project: &Project, queries: &DaxQueries, kind: &Kind, c: &mut Changes) -> Result<(), Error> {
    let dir = folder(project, kind).ok_or_else(|| Error::NoModel(project.root.clone()))?;
    if queries.tabs.len() > MAX_QUERY_TABS {
        return Err(Error::BadDefinition(dir, kind.too_many));
    }
    for (i, t) in queries.tabs.iter().enumerate() {
        check_query_name(&t.name).map_err(|why| Error::BadDefinition(dir.join(&t.name), why))?;
        if queries.tabs.iter().take(i).any(|o| same_tab(&o.name, &t.name)) {
            return Err(Error::BadDefinition(dir.join(&t.name), kind.same_name));
        }
    }
    if queries.tabs.is_empty() && !dir.is_dir() {
        return Ok(());
    }
    for t in &queries.tabs {
        // (a mark at the start of a file is no part of its text: one of the text comes after another)
        let mark = if t.text.starts_with('\u{feff}') {
            "\u{feff}"
        } else {
            ""
        };
        let text = format!("{mark}{}", t.text);
        c.write(dir.join(format!("{}{}", t.name, kind.ext)), text.into());
    }
    if dir.is_dir() {
        for (name, path) in tab_files(&dir, kind)? {
            if !queries.tabs.iter().any(|t| t.name == name) {
                c.remove(path);
            }
        }
    }
    let mut settings = read_settings(&dir, kind).ok().flatten().unwrap_or_default();
    if !settings.contains_key("version") {
        settings.insert("version".into(), json!(SETTINGS_VERSION));
    }
    settings.insert(
        "tabOrder".into(),
        Value::Array(queries.tabs.iter().map(|t| json!(t.name)).collect()),
    );
    let default = queries
        .default_tab
        .as_ref()
        .and_then(|d| queries.tabs.iter().find(|t| t.name.eq_ignore_ascii_case(d)))
        .or(queries.tabs.first())
        .map(|t| t.name.clone());
    match default {
        Some(d) => {
            settings.insert("defaultTab".into(), json!(d));
        }
        None => {
            settings.remove("defaultTab");
        }
    }
    let path = dir.join(kind.settings);
    let text =
        serde_json::to_string_pretty(&Value::Object(settings)).map_err(|e| Error::Json(path.clone(), e))?;
    c.write(path, text.into_bytes());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;
    use crate::{ModelFormat, create_project};
    use bicraft_model::SemanticModel;

    fn project(name: &str) -> (TempDir, Project) {
        let tmp = TempDir::new(&format!("pbip-daxq-{name}"));
        let model = SemanticModel {
            name: "Shop".into(),
            ..Default::default()
        };
        let p = create_project(&tmp.join("out"), "Shop", &model, ModelFormat::Tmdl).unwrap();
        (tmp, p)
    }

    fn q(name: &str, text: &str) -> DaxQuery {
        DaxQuery {
            name: name.into(),
            text: text.into(),
        }
    }

    #[test]
    fn queries_round_trip_byte_for_byte() {
        let (_tmp, p) = project("rt");
        assert_eq!(read_dax_queries(&p).unwrap(), None);
        let queries = DaxQueries {
            tabs: vec![
                q("Sales by year", "// LF\nEVALUATE\n    VALUES('Date'[Year])\n"),
                q("Query 1", "EVALUATE\r\n    {1}\r\n"),
                q("Été", "EVALUATE {\"é\"}"),
                q("Marked", "\u{feff}EVALUATE {1}"),
            ],
            default_tab: Some("query 1".into()),
        };
        write_dax_queries(&p, &queries).unwrap();
        let dir = p.semantic_model.clone().unwrap().join("DAXQueries");
        assert_eq!(
            std::fs::read(dir.join("Query 1.dax")).unwrap(),
            b"EVALUATE\r\n    {1}\r\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join(".pbi/daxQueries.json")).unwrap(),
            "{\n  \"version\": \"1.0.0\",\n  \"tabOrder\": [\n    \"Sales by year\",\n    \"Query 1\",\n    \"Été\",\n    \"Marked\"\n  ],\n  \"defaultTab\": \"Query 1\"\n}"
        );
        let back = read_dax_queries(&p).unwrap().unwrap();
        assert_eq!(back.tabs, queries.tabs);
        assert_eq!(back.default_tab.as_deref(), Some("Query 1"));
        // written again: the same bytes
        let before: Vec<Vec<u8>> = [
            "Sales by year.dax",
            "Query 1.dax",
            "Été.dax",
            "Marked.dax",
            ".pbi/daxQueries.json",
        ]
        .iter()
        .map(|f| std::fs::read(dir.join(f)).unwrap())
        .collect();
        write_dax_queries(&p, &back).unwrap();
        let after: Vec<Vec<u8>> = [
            "Sales by year.dax",
            "Query 1.dax",
            "Été.dax",
            "Marked.dax",
            ".pbi/daxQueries.json",
        ]
        .iter()
        .map(|f| std::fs::read(dir.join(f)).unwrap())
        .collect();
        assert_eq!(before, after);
        // a tab closed: its file goes, other settings members stay
        let mut json: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(".pbi/daxQueries.json")).unwrap())
                .unwrap();
        json["other"] = json!(7);
        std::fs::write(dir.join(".pbi/daxQueries.json"), json.to_string()).unwrap();
        write_dax_queries(
            &p,
            &DaxQueries {
                tabs: vec![q("Query 1", "EVALUATE {2}")],
                default_tab: None,
            },
        )
        .unwrap();
        assert!(!dir.join("Sales by year.dax").exists());
        let json: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(".pbi/daxQueries.json")).unwrap())
                .unwrap();
        assert_eq!(json["other"], 7);
        assert_eq!(json["defaultTab"], "Query 1");
    }

    #[test]
    fn files_not_in_the_tab_order_come_after_and_bad_files_are_errors() {
        let (_tmp, p) = project("order");
        let dir = p.semantic_model.clone().unwrap().join("DAXQueries");
        std::fs::create_dir_all(dir.join(".pbi")).unwrap();
        std::fs::write(dir.join("b.dax"), "EVALUATE {2}").unwrap();
        std::fs::write(dir.join("a.DAX"), "\u{feff}EVALUATE {1}").unwrap();
        std::fs::write(dir.join("c.dax"), "EVALUATE {3}").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        std::fs::write(
            dir.join(".pbi/daxQueries.json"),
            r#"{"tabOrder": ["c", "missing", "C"], "defaultTab": "nope"}"#,
        )
        .unwrap();
        let back = read_dax_queries(&p).unwrap().unwrap();
        let names: Vec<&str> = back.tabs.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["c", "a", "b"]);
        assert_eq!(back.tabs[1].text, "EVALUATE {1}");
        assert_eq!(back.default_tab, None);
        std::fs::write(dir.join(".pbi/daxQueries.json"), "{oops").unwrap();
        assert!(read_dax_queries(&p).is_err());
        std::fs::write(dir.join(".pbi/daxQueries.json"), "[]").unwrap();
        assert_eq!(read_dax_queries(&p).unwrap().unwrap().tabs.len(), 3);
        std::fs::write(dir.join("bad.dax"), [0xff, 0xfe, 0x00]).unwrap();
        assert!(read_dax_queries(&p).is_err());
    }

    #[test]
    fn names_that_are_not_file_names_are_refused_before_anything_is_written() {
        let (_tmp, p) = project("names");
        let long = "\u{1f600}".repeat(100);
        for bad in [
            "",
            " x",
            "x.",
            "a/b",
            "a:b",
            "CON",
            "com1.x",
            "aux .x",
            "COM\u{b9}",
            "..",
            "a\u{7}",
            "a\u{ffff}",
            &long,
        ] {
            assert!(check_query_name(bad).is_err(), "{bad:?}");
            let r = write_dax_queries(
                &p,
                &DaxQueries {
                    tabs: vec![q("ok", "EVALUATE {1}"), q(bad, "EVALUATE {1}")],
                    default_tab: None,
                },
            );
            assert!(r.is_err(), "{bad:?}");
        }
        assert!(check_query_name("Query 1").is_ok());
        assert!(check_query_name("CONSOLE").is_ok());
        for (a, b) in [("A", "a"), ("stra\u{df}e", "STRASSE"), ("\u{e9}", "e\u{301}")] {
            let dup = DaxQueries {
                tabs: vec![q(a, ""), q(b, "")],
                default_tab: None,
            };
            assert!(write_dax_queries(&p, &dup).is_err(), "{a} {b}");
        }
        assert!(!p.semantic_model.clone().unwrap().join("DAXQueries").exists());
        // no tabs and no folder: nothing is written
        write_dax_queries(&p, &DaxQueries::default()).unwrap();
        assert!(!p.semantic_model.clone().unwrap().join("DAXQueries").exists());
    }

    /// G98: the TMDL view's tabs go into their own folder, as `.tmdl` files with
    /// `tmdlscripts.json`, apart from the DAX queries.
    #[test]
    fn tmdl_scripts_round_trip_in_their_own_folder() {
        let (_tmp, p) = project("tmdl");
        assert_eq!(read_tmdl_scripts(&p).unwrap(), None);
        let scripts = TmdlScripts {
            tabs: vec![
                q("Script 1", "createOrReplace\n\n\tref table Sales\n"),
                q("Measures", "createOrReplace\r\n"),
            ],
            default_tab: Some("measures".into()),
        };
        write_tmdl_scripts(&p, &scripts).unwrap();
        let dir = p.semantic_model.clone().unwrap().join("TMDLScripts");
        assert_eq!(
            std::fs::read(dir.join("Measures.tmdl")).unwrap(),
            b"createOrReplace\r\n"
        );
        let json: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(".pbi/tmdlscripts.json")).unwrap())
                .unwrap();
        assert_eq!(json["tabOrder"], json!(["Script 1", "Measures"]));
        assert_eq!(json["defaultTab"], "Measures");
        let back = read_tmdl_scripts(&p).unwrap().unwrap();
        assert_eq!(
            back,
            TmdlScripts {
                default_tab: Some("Measures".into()),
                ..scripts
            }
        );
        // the DAX query tabs are another folder; a .dax file is not a script
        std::fs::write(dir.join("stray.dax"), "EVALUATE {1}").unwrap();
        assert_eq!(read_tmdl_scripts(&p).unwrap().unwrap().tabs.len(), 2);
        assert_eq!(read_dax_queries(&p).unwrap(), None);
        // a closed tab's file goes
        write_tmdl_scripts(
            &p,
            &TmdlScripts {
                tabs: vec![q("Measures", "createOrReplace\n")],
                default_tab: None,
            },
        )
        .unwrap();
        assert!(!dir.join("Script 1.tmdl").exists());
        assert!(dir.join("stray.dax").exists());
    }
}
