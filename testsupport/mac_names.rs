//! The names of a folder judged as a Mac's disk judges them, on every system: no two of a folder
//! may be one name there, and none may hold a character it refuses (`bicraft_env::names`). A test
//! that writes files of hostile names calls [`check`] on what it wrote, so Linux and Windows fail
//! where a Mac would lose a file.
//!
//! Not a crate: a test includes this file with a `#[path]` attribute, as `tempdir.rs`; its crate
//! needs `bicraft-env` in its (dev-)dependencies.
#![allow(dead_code)]

use std::collections::HashMap;
use std::path::Path;

/// `Err` names the first file or folder under `root` that a Mac would refuse or take for another.
pub fn check(root: &Path) -> Result<(), String> {
    let mut seen: HashMap<String, String> = HashMap::new();
    for entry in std::fs::read_dir(root).map_err(|e| format!("{}: {e}", root.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|n| format!("{n:?} is not Unicode"))?;
        if let Some(c) = name.chars().find(|c| bicraft_env::names::refused(*c)) {
            return Err(format!("{name:?} holds {c:?}, which a Mac refuses"));
        }
        if let Some(first) = seen.insert(bicraft_env::names::key(&name), name.clone()) {
            return Err(format!("{first:?} and {name:?} are one file on a Mac"));
        }
        if entry.path().is_dir() {
            check(&entry.path())?;
        }
    }
    Ok(())
}
