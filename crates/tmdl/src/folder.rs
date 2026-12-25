//! Writing TMDL documents into a `definition/` folder: the files to write and the stale ones to
//! remove.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use bicraft_env::changes::Changes;

use crate::{Error, collect_files};

/// Adds to `changes` what makes `dir` hold `docs` and no other `.tmdl` file. Nothing is written.
pub(crate) fn plan(docs: Vec<(String, String)>, dir: &Path, changes: &mut Changes) -> Result<(), Error> {
    for (relative, _) in &docs {
        check_relative(relative)?;
    }
    let mut folders = HashSet::new();
    for (relative, _) in &docs {
        if let Some((folder, _)) = relative.split_once('/')
            && folders.insert(folder)
        {
            check_dir(&dir.join(folder))?;
        }
        let path = join(dir, relative);
        if path.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(Error::Symlink(path));
        }
    }

    // Remove `.tmdl` files the model no longer produces. A file listed under a produced name is
    // kept; one whose name matches a produced one only when case is ignored is compared by
    // identity (canonical paths), so a case-only rename on a case-insensitive file system is
    // kept while a stale file on a case-sensitive one is removed.
    let written: HashSet<&str> = docs.iter().map(|(r, _)| r.as_str()).collect();
    let mut by_lowercase: HashMap<String, Vec<&str>> = HashMap::new();
    for (relative, _) in &docs {
        by_lowercase
            .entry(relative.to_lowercase())
            .or_default()
            .push(relative);
    }
    let mut existing = Vec::new();
    if dir.symlink_metadata().is_ok() {
        collect_files(dir, dir, 0, &mut existing)?;
    }
    for (relative, path, _) in existing {
        if written.contains(relative.as_str()) {
            continue;
        }
        let same_file = match by_lowercase.get(&relative.to_lowercase()) {
            None => false,
            Some(candidates) => {
                let this = canonical(&path)?;
                let mut same = false;
                for c in candidates {
                    // not there: it is a file to come, another one than this
                    same |= std::fs::canonicalize(join(dir, c)).is_ok_and(|p| p == this);
                }
                same
            }
        };
        if !same_file {
            changes.remove(path);
        }
    }
    for (relative, text) in docs {
        changes.write(join(dir, &relative), text.into_bytes());
    }
    Ok(())
}

fn join(dir: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .fold(dir.to_path_buf(), |p, part| p.join(part))
}

/// A produced path must be one or two plain components ending in `.tmdl`.
fn check_relative(relative: &str) -> Result<(), Error> {
    let parts: Vec<&str> = relative.split('/').collect();
    let ok = (1..=2).contains(&parts.len())
        && parts.iter().all(|p| {
            !p.is_empty()
                && *p != "."
                && *p != ".."
                && !p.contains(['\\', ':', '/'])
                && !p.chars().any(char::is_control)
        })
        && relative.ends_with(".tmdl");
    if ok {
        Ok(())
    } else {
        Err(Error::UnsafePath(relative.to_string()))
    }
}

/// A sub-folder that is there must be one, not a symbolic link.
fn check_dir(path: &Path) -> Result<(), Error> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(Error::Symlink(path.to_path_buf())),
        Ok(meta) if !meta.is_dir() => Err(Error::Io(
            path.to_path_buf(),
            std::io::Error::new(std::io::ErrorKind::AlreadyExists, "not a directory"),
        )),
        _ => Ok(()),
    }
}

fn canonical(path: &Path) -> Result<PathBuf, Error> {
    std::fs::canonicalize(path).map_err(|e| Error::Io(path.to_path_buf(), e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_relative_paths_are_refused() {
        for bad in [
            "../x.tmdl",
            "tables/../x.tmdl",
            "/x.tmdl",
            "a/b/c.tmdl",
            "x.txt",
            "tables\\x.tmdl",
            "c:x.tmdl",
            "",
            "tables/",
            "a\u{0}.tmdl",
        ] {
            assert!(check_relative(bad).is_err(), "{bad:?}");
        }
        for good in ["model.tmdl", "tables/a%2Fb.tmdl", "tables/...tmdl"] {
            assert!(check_relative(good).is_ok(), "{good:?}");
        }
    }
}
