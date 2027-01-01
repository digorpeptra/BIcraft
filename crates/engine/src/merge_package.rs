//! The three-way merge of a PBIX or a PBIT (`file.merge` on packages, `docs/dev/diff.md`, "Merging a package"):
//! the three versions are put in projects, merged as those are ([`crate::merge_project`]), and what comes of it
//! is saved into ours, whose rows it keeps.
//! Role: merge pbix

use std::path::Path;

use serde_json::json;

use crate::Session;
use crate::merge::OnConflict;
use crate::merge_check::Content;
use crate::merge_project::{self, Outcome};

/// The extension of a package's name: `pbix` or `pbit`.
pub(crate) fn extension(path: &str) -> Option<&'static str> {
    let ext = Path::new(path).extension()?.to_str()?;
    ["pbix", "pbit"].into_iter().find(|p| ext.eq_ignore_ascii_case(p))
}

/// Merges the packages at `paths`, git's temporary copies of `name` when they have no extension of their own.
/// `out`: a package, or a folder for a project. The answer's second part is whether it was written: a package holds
/// no conflict markers, so one is written only once each conflict has a side (`on_conflict`).
pub(crate) fn merge(
    s: &Session,
    paths: [&str; 3],
    name: &str,
    out: Option<&str>,
    on_conflict: OnConflict,
) -> Result<(Outcome, bool), String> {
    let kind = extension(name).ok_or_else(|| format!("{name} is not a .pbix or a .pbit"))?;
    let dir = bicraft_env::scratch::Scratch::new("merge")
        .map_err(|e| format!("cannot create a temporary folder: {e}"))?;
    let stem = Path::new(name)
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("Report");
    let mut packages = Vec::new();
    let mut projects = Vec::new();
    for (what, path) in ["base", "ours", "theirs"].into_iter().zip(paths) {
        if merge_project::is_project(path) {
            return Err(format!(
                "{what} is a project and {name} a package: give three packages, or three projects"
            ));
        }
        let from = if extension(path).is_some() {
            Path::new(path).to_path_buf()
        } else {
            // the name says what git's copy is
            let copy = dir.join(format!("{what}.{kind}"));
            bicraft_env::files::copy(Path::new(path), &copy).map_err(|e| format!("{what}: {path}: {e}"))?;
            copy
        };
        let to = dir.join(what).join(format!("{stem}.pbip"));
        Session::new()
            .execute(
                "file.convert",
                &json!({"from": from, "to": to, "format": "pbip-tmdl", "cache": false}),
            )
            // (the file as it was given, not the copy of it)
            .map_err(|e| format!("{what}: {}", e.replace(&*from.to_string_lossy(), path)))?;
        packages.push(from);
        projects.push(to.to_string_lossy().into_owned());
    }
    // (each conversion gives its project numbers of its own, which nobody changed)
    for item in ["Report", "SemanticModel"] {
        let own = |what: &str| dir.join(what).join(format!("{stem}.{item}")).join(".platform");
        if let Ok(numbers) = std::fs::read(own("ours")) {
            for what in ["base", "theirs"].iter().filter(|w| own(w).is_file()) {
                std::fs::write(own(what), &numbers).map_err(|e| format!("{what}: {e}"))?;
            }
        }
    }
    let ([base, ours, theirs], [_, package, _]) = (projects.as_slice(), packages.as_slice()) else {
        return Err("internal: three versions".into());
    };
    // git's own `%A` has no extension either
    let folder = out.filter(|o| extension(o).is_none() && Some(*o) != paths.get(1).copied());
    let mut m = merge_project::merge(
        &Session::new(),
        [base.as_str(), ours.as_str(), theirs.as_str()],
        folder,
        on_conflict,
    )?;
    let Some(out) = out else {
        return Ok((m, false));
    };
    if folder.is_some() {
        return Ok((m, true));
    }
    if on_conflict == OnConflict::Markers && !m.conflicts.is_empty() {
        return Ok((m, false));
    }
    let Some(content) = m.content.take() else {
        return Err("the merged file does not read: nothing was written".into());
    };
    let to = dir.join(format!("merged.{kind}"));
    if let Some(why) = write(s, package, &to, content)? {
        m.problems
            .push(json!({"severity": "warning", "object": "model", "message": why}));
    }
    bicraft_env::files::copy(&to, Path::new(out)).map_err(|e| format!("{out}: {e}"))?;
    Ok((m, true))
}

/// Saves `content` at `to` over the rows of `package`. The answer says that tables were written without rows, when
/// their source does not run here.
fn write(s: &Session, package: &Path, to: &Path, content: Content) -> Result<Option<String>, String> {
    let mut o = Session::new();
    o.data_root.clone_from(&s.data_root);
    o.execute("file.open", &json!({"path": package}))?;
    o.dirty = content.model != o.model;
    o.report_dirty = content.report != o.report;
    (o.model, o.report) = (content.model, content.report);
    let Err(why) = o.execute("file.save_as", &json!({"path": to})) else {
        return Ok(None);
    };
    match o.execute("file.save_as", &json!({"path": to, "empty_tables": true})) {
        Ok(_) => Ok(Some(format!(
            "tables were written without rows, refresh the file to load them: {why}"
        ))),
        Err(_) => Err(why),
    }
}
