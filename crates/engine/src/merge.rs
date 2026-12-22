//! `file.merge` (`docs/diff.md`, "Merging branches"): a three-way merge by object of one file of a
//! PBIP project, as git's merge driver calls it: a `.tmdl` file, `model.bim`, or a PBIR JSON file.
//! Role: merge tmdl tmsl report
//!
//! The format comes from the file's name (`path`, else `ours`'s): git hands its driver temporary
//! copies, so the CLI passes the real name. TMDL merges in `bicraft-tmdl` ([`bicraft_tmdl::merge`]),
//! JSON in `bicraft-diff` ([`bicraft_diff::merge::merge_json`]). Nothing is written without `out`
//! or `report`, so a reader may run it without them.

use std::io::Read as _;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::Session;
use crate::export_data::write_file;
use crate::params::{allow, opt_str, str_param};

/// Largest version read (each of the three).
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// PBIR files merged by object, by exact name (`*.bookmark.json` too).
const PBIR_FILES: &[&str] = &[
    "report.json",
    "pages.json",
    "page.json",
    "visual.json",
    "bookmarks.json",
];

/// What a file merges as: `tmdl`, `tmsl` or `pbir`, from its name.
pub(crate) fn merge_kind(path: &str) -> Option<&'static str> {
    let name = Path::new(path).file_name()?.to_str()?.to_ascii_lowercase();
    if name.ends_with(".tmdl") {
        Some("tmdl")
    } else if name.ends_with(".bim") {
        Some("tmsl")
    } else if PBIR_FILES.contains(&name.as_str()) || name.ends_with(".bookmark.json") {
        Some("pbir")
    } else {
        None
    }
}

fn read(what: &str, path: &str) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{what} {path}: {e}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{what} {path}: {e}"))?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > MAX_BYTES) {
        return Err(format!("{what} {path} is larger than {MAX_BYTES} bytes"));
    }
    String::from_utf8(bytes).map_err(|_| format!("{what} {path}: not UTF-8 text"))
}

fn text(v: Option<String>) -> Value {
    v.map_or(Value::Null, Value::String)
}

/// `file.merge {base, ours, theirs, path?, out?, report?}`.
pub(crate) fn file_merge(_s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["base", "ours", "theirs", "path", "out", "report"])?;
    let (base_path, ours_path, theirs_path) = (
        str_param(p, "base")?,
        str_param(p, "ours")?,
        str_param(p, "theirs")?,
    );
    let name = opt_str(p, "path")?.unwrap_or(ours_path);
    let kind = merge_kind(name).ok_or_else(|| {
        format!(
            "{name} is not merged by object: only .tmdl files, model.bim and PBIR report.json, pages.json, \
             page.json, visual.json and bookmarks are (merge it line by line instead)"
        )
    })?;
    let (base, ours, theirs) = (
        read("base", base_path)?,
        read("ours", ours_path)?,
        read("theirs", theirs_path)?,
    );
    let (merged, conflicts) = if kind == "tmdl" {
        let m = bicraft_tmdl::merge(name, &base, &ours, &theirs)
            .map_err(|e| format!("cannot merge by object: {e}"))?;
        let conflicts: Vec<Value> = m
            .conflicts
            .into_iter()
            .map(|c| {
                json!({"path": c.path, "property": c.property, "base": text(c.base), "ours": text(c.ours), "theirs": text(c.theirs)})
            })
            .collect();
        (m.text, conflicts)
    } else {
        let m = bicraft_diff::merge::merge_json(&base, &ours, &theirs)
            .map_err(|e| format!("cannot merge {name} by object: {e}"))?;
        let conflicts: Vec<Value> = m
            .conflicts
            .into_iter()
            .map(|c| json!({"path": c.path, "property": c.property, "base": c.base, "ours": c.ours, "theirs": c.theirs}))
            .collect();
        (m.text, conflicts)
    };
    let clean = conflicts.is_empty();
    let mut result = Map::new();
    result.insert("kind".into(), json!(kind));
    result.insert("clean".into(), json!(clean));
    if let Some(report) = opt_str(p, "report")? {
        let doc = json!({
            "path": name,
            "base": base_path,
            "ours": ours_path,
            "theirs": theirs_path,
            "kind": kind,
            "clean": clean,
            "conflicts": conflicts,
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
        write_file(Path::new(report), &bytes)?;
        result.insert("report".into(), json!(report));
    }
    result.insert("conflicts".into(), Value::Array(conflicts));
    match opt_str(p, "out")? {
        Some(out) if out.trim().is_empty() => {
            return Err("`out` is empty: give the file to write, or leave it out".into());
        }
        Some(out) => {
            write_file(Path::new(out), merged.as_bytes())?;
            result.insert("out".into(), json!(out));
        }
        None => {
            result.insert("text".into(), json!(merged));
        }
    }
    Ok(Value::Object(result))
}
