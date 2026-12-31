//! Saving into a project: the model, the report and the files beside them, all of them or none.
//! The changes are gathered first, then committed together ([`bicraft_env::changes`]), so a crash,
//! a full disk or a file in use leaves the project as it was, and [`locate`](crate::locate)
//! finishes a save that was cut short.
//!
//! Role: write project

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use bicraft_env::changes::{self, Changes, Commit, CommitError, Planned, Recovered};
use bicraft_model::SemanticModel;
use bicraft_report::Report;

use crate::{DaxQueries, Error, Project, TmdlScripts};

/// What a save does with a file the project keeps beside its model.
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Beside<'a> {
    #[default]
    Keep,
    Write(&'a str),
    /// The project no longer has one.
    Remove,
}

/// What a save writes; what is `None` stays as it is on the disk.
#[derive(Default, Clone, Copy)]
pub struct Save<'a> {
    pub model: Option<&'a SemanticModel>,
    pub report: Option<&'a Report>,
    /// `diagramLayout.json`.
    pub diagram: Beside<'a>,
    /// `.pbi/editorSettings.json`.
    pub editor: Beside<'a>,
    pub dax_queries: Option<&'a DaxQueries>,
    pub tmdl_scripts: Option<&'a TmdlScripts>,
}

/// Which paths of a project's folder a save may change: the items' files, a `.pbip` file and
/// `.gitignore`. A list of changes found in a folder is held to it.
fn allowed(rel: &str) -> bool {
    let mut parts = rel.split('/');
    let top = parts.next().unwrap_or_default().to_ascii_lowercase();
    if !rel.contains('/') && (top == ".gitignore" || top.ends_with(".pbip")) {
        return true;
    }
    [".semanticmodel", ".dataset", ".report"]
        .iter()
        .any(|s| top.ends_with(s))
        && parts.all(|p| !p.to_ascii_lowercase().starts_with(".git"))
}

/// Finishes (or takes back) what a save that was interrupted left in the project of `path`, and
/// says what it did. [`locate`](crate::locate) does the same, and [`finished_meanwhile`] tells it.
pub fn finish_interrupted_save(path: &Path) -> Result<Option<Recovered>, Error> {
    let root = crate::root_of(path);
    changes::recover(&root, &allowed).map_err(|e| Error::Interrupted(root, e))
}

thread_local! {
    /// The projects whose interrupted save [`crate::locate`] dealt with, and how.
    static UNTOLD: RefCell<Vec<(PathBuf, Recovered)>> = const { RefCell::new(Vec::new()) };
}

/// Most of them kept for whoever tells them.
const MOST_UNTOLD: usize = 20;

/// [`finish_interrupted_save`] for a caller that has no place to say what it did.
pub(crate) fn finish_to_tell(path: &Path) -> Result<(), Error> {
    if let Some(done) = finish_interrupted_save(path)? {
        untold(crate::root_of(path), done);
    }
    Ok(())
}

/// Keeps what became of the interrupted save of `root` for [`finished_meanwhile`].
pub(crate) fn untold(root: PathBuf, done: Recovered) {
    UNTOLD.with(|u| {
        let mut untold = u.borrow_mut();
        if untold.len() < MOST_UNTOLD {
            untold.push((root, done));
        }
    });
}

/// The interrupted saves this thread finished or took back on its way to a project since it was asked last, each
/// with the project's folder.
pub fn finished_meanwhile() -> Vec<(PathBuf, Recovered)> {
    UNTOLD.with(|u| std::mem::take(&mut *u.borrow_mut()))
}

/// Writes what `save` holds into the project, which is held from the moment its files are listed: no other
/// BIcraft process changes them before they are replaced. `check` runs when everything is written next to the
/// project and nothing has changed yet, with the changes to come: an error there stops the save.
pub fn save(
    project: &Project,
    save: &Save<'_>,
    check: &mut dyn FnMut(&[Planned]) -> Result<(), String>,
) -> Result<(), Error> {
    write(&project.root, || plan(project, save), check)
}

fn plan(project: &Project, save: &Save<'_>) -> Result<Changes, Error> {
    let mut c = Changes::new();
    if let Some(m) = save.model {
        crate::create::plan_model(project, m, &mut c)?;
    }
    // a file that is not there is none to remove
    let mut remove = |rel: &str| {
        let path = project.semantic_model.as_ref().map(|dir| dir.join(rel));
        path.filter(|p| p.symlink_metadata().is_ok())
            .into_iter()
            .for_each(|p| c.remove(p));
    };
    if save.diagram == Beside::Remove {
        remove(crate::DIAGRAM_LAYOUT);
    }
    if save.editor == Beside::Remove {
        remove(crate::EDITOR_SETTINGS);
    }
    if let Beside::Write(text) = save.diagram {
        crate::extras::plan_diagram_layout(project, text, &mut c)?;
    }
    if let Beside::Write(text) = save.editor {
        crate::editor_settings::plan_editor_settings(project, text, &mut c)?;
    }
    if let Some(r) = save.report {
        crate::report::plan_report(project, r, &mut c)?;
    }
    if let Some(q) = save.dax_queries {
        crate::dax_queries::plan_dax_queries(project, q, &mut c)?;
    }
    if let Some(q) = save.tmdl_scripts {
        crate::dax_queries::plan_tmdl_scripts(project, q, &mut c)?;
    }
    Ok(c)
}

/// Writes the files of `c` over those of the project in `root` (a merge), as [`save`] does.
pub fn replace_files(
    root: &Path,
    c: Changes,
    check: &mut dyn FnMut(&[Planned]) -> Result<(), String>,
) -> Result<(), Error> {
    write(root, || Ok(c), check)
}

/// Makes a project out of its files in `root`, where nothing has their names: all of them or none.
/// `files`: the path of each from `root`, `/`-separated.
pub fn create_files<'f>(
    root: &Path,
    files: impl IntoIterator<Item = (&'f str, &'f [u8])>,
) -> Result<(), Error> {
    // (refused, a folder made for it goes again)
    let _made = bicraft_env::files::create_dirs(root).map_err(|e| Error::Io(root.into(), e))?;
    let write = || {
        let commit = Commit::begin(root, &allowed)?;
        let dir = match commit.new_items() {
            Ok(dir) => dir,
            Err(e) => {
                commit.abandon();
                return Err(e);
            }
        };
        let mut c = Changes::new();
        let mut items: Vec<String> = Vec::new();
        for (rel, bytes) in files {
            c.write(
                rel.split('/').fold(dir.clone(), |p, part| p.join(part)),
                bytes.to_vec(),
            );
            let top = rel.split('/').next().unwrap_or_default();
            if !items.iter().any(|i| i == top) {
                items.push(top.to_string());
            }
        }
        // the .pbip file last: with it, the project is there
        items.sort_by_key(|i| i.to_ascii_lowercase().ends_with(".pbip"));
        if let Err(e) = c.apply_new() {
            commit.abandon();
            return Err(e);
        }
        commit.finish(Changes::new(), &items, &mut |_| Ok(()))
    };
    write().map_err(Error::Write)
}

/// [`write()`] with nothing to check.
pub(crate) fn write_all(project: &Project, c: Changes) -> Result<(), Error> {
    write(&project.root, || Ok(c), &mut |_| Ok(()))
}

/// Makes the changes `plan` lists, once `root` is held.
fn write(
    root: &Path,
    plan: impl FnOnce() -> Result<Changes, Error>,
    check: &mut dyn FnMut(&[Planned]) -> Result<(), String>,
) -> Result<(), Error> {
    if Commit::is_new(root) {
        return plan()?.apply_new().map_err(Error::Write);
    }
    // an item that is a link, or a project folder that takes no new file: each file whole
    let alone = |c: Changes, check: &mut dyn FnMut(&[Planned]) -> Result<(), String>| {
        check(&[])
            .map_err(CommitError::Refused)
            .and_then(|()| c.apply_each())
            .map_err(Error::Write)
    };
    let commit = Commit::begin(root, &allowed);
    let planned = plan().map(|c| (changes::can_commit(root, &c), c));
    match (commit, planned) {
        (Ok(commit), Ok((true, c))) => commit.finish(c, &[], check).map_err(Error::Write),
        (commit, planned) => {
            // (let go before each file is held in its turn)
            let refused = commit.map(Commit::abandon).err();
            match (refused, planned?) {
                (Some(CommitError::Io(_, e)), (true, c))
                    if e.kind() == std::io::ErrorKind::PermissionDenied =>
                {
                    alone(c, check)
                }
                (Some(e), (true, _)) => Err(Error::Write(e)),
                (_, (_, c)) => alone(c, check),
            }
        }
    }
}

/// Makes the new project `<name>` in `parent`, whole or not at all: `build` makes it (with
/// [`create_project`](crate::create_project) and the writers) in the folder it is given, and it
/// comes to `parent` once it is complete.
pub fn create_whole(
    parent: &Path,
    name: &str,
    build: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Project, Error> {
    whole(parent, name, true, build)
}

/// [`create_whole`] for a copy of a project, with the files `build` gives it and no other (`.gitignore`).
pub fn copy_whole(
    parent: &Path,
    name: &str,
    build: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Project, Error> {
    whole(parent, name, false, build)
}

fn whole(
    parent: &Path,
    name: &str,
    new: bool,
    build: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Project, Error> {
    crate::validate_project_name(name)?;
    let _made = bicraft_env::files::create_dirs(parent).map_err(|e| Error::Io(parent.into(), e))?;
    let commit = Commit::begin(parent, &allowed).map_err(Error::Write)?;
    let made = (|| {
        crate::create::ensure_free(parent, name)?;
        let dir = commit.new_items().map_err(Error::Write)?;
        build(&dir).map_err(|e| {
            // the user knows the folder asked for, not the one it is built in
            Error::Create(e.replace(&dir.display().to_string(), &parent.display().to_string()))
        })?;
        // the .pbip file last: with it, the project is there
        let items = [".SemanticModel", ".Report", ".pbip"].map(|s| format!("{name}{s}"));
        let there = |i: &String| dir.join(i).symlink_metadata().is_ok();
        let items: Vec<String> = items.into_iter().filter(there).collect();
        let mut c = Changes::new();
        if new {
            crate::create::plan_gitignore(parent, &mut c)?;
        }
        Ok((c, items))
    })();
    let (c, items) = match made {
        Ok(c) => c,
        Err(e) => {
            commit.abandon();
            return Err(e);
        }
    };
    commit.finish(c, &items, &mut |_| Ok(())).map_err(Error::Write)?;
    crate::locate(&parent.join(format!("{name}.pbip")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;
    use crate::{ModelFormat, create_project, locate, read_model, read_report};

    #[test]
    fn only_a_projects_files_are_allowed() {
        for ok in [
            "S.pbip",
            ".gitignore",
            "S.SemanticModel/definition/tables/a.tmdl",
            "S.SemanticModel/.pbi/cache.abf",
            "s.report/.platform",
        ] {
            assert!(allowed(ok), "{ok}");
        }
        for no in [
            ".git/config",
            "S.Report/.git/hooks/x",
            "S.Report/.gitattributes",
            "run.sh",
            "src/S.pbip",
            ".github/x",
        ] {
            assert!(!allowed(no), "{no}");
        }
    }

    #[test]
    fn a_report_that_cannot_be_written_leaves_the_model_as_it_was() {
        let dir = TempDir::new("pbip-save-all");
        let model = SemanticModel {
            name: "Shop".into(),
            ..Default::default()
        };
        let p = create_project(&dir, "Shop", &model, ModelFormat::Tmdl).unwrap();
        let before = read_model(&p).unwrap();
        let mut report = read_report(&p).unwrap();
        let mut new = before.clone();
        new.culture = Some("fr-FR".into());
        // the page's folder cannot be made: a file has its name
        let page = report.pages[0].clone();
        report.pages.push(bicraft_report::Page {
            name: "second".into(),
            ..page
        });
        std::fs::write(dir.join("Shop.Report/definition/pages/second"), "in the way").unwrap();
        let s = Save {
            model: Some(&new),
            report: Some(&report),
            ..Default::default()
        };
        assert!(save(&p, &s, &mut |_| Ok(())).is_err());
        assert_eq!(read_model(&p).unwrap(), before);
        assert!(!dir.join(changes::STAGING).exists());
        // and both are written once it can be
        std::fs::remove_file(dir.join("Shop.Report/definition/pages/second")).unwrap();
        save(&p, &s, &mut |_| Ok(())).unwrap();
        assert_eq!(read_model(&p).unwrap().culture.as_deref(), Some("fr-FR"));
        assert_eq!(read_report(&p).unwrap().pages.len(), 2);
    }

    /// An item that is a link is written file by file: a failure does not claim nothing changed.
    #[cfg(unix)]
    #[test]
    fn a_linked_item_is_saved_file_by_file() {
        let dir = TempDir::new("pbip-save-link");
        let model = SemanticModel::default();
        create_project(&dir, "Shop", &model, ModelFormat::Tmdl).unwrap();
        let (item, real) = (dir.join("Shop.SemanticModel"), dir.join("elsewhere"));
        std::fs::rename(&item, &real).unwrap();
        std::os::unix::fs::symlink(&real, &item).unwrap();
        let p = locate(&dir.join("Shop.pbip")).unwrap();
        let mut new = read_model(&p).unwrap();
        new.culture = Some("fr-FR".into());
        crate::save_model(&p, &new).unwrap();
        assert_eq!(read_model(&p).unwrap().culture.as_deref(), Some("fr-FR"));
        assert!(item.symlink_metadata().unwrap().file_type().is_symlink());
        new.culture = Some("de-DE".into());
        std::fs::create_dir(real.join("definition/model.tmdl.bicraft-tmp")).unwrap();
        let only = crate::save_model(&p, &new).unwrap_err();
        assert!(matches!(only, Error::Write(CommitError::Io(..))), "{only}");
        new.tables.push(bicraft_model::Table {
            name: "T".into(),
            ..Default::default()
        });
        let one_of_two = crate::save_model(&p, &new).unwrap_err();
        assert!(
            matches!(one_of_two, Error::Write(CommitError::Partly(..))),
            "{one_of_two}"
        );
    }

    #[test]
    fn a_new_project_that_fails_leaves_nothing_and_its_name_free() {
        let dir = TempDir::new("pbip-create-whole");
        let model = SemanticModel::default();
        let make = |fail: bool| {
            create_whole(&dir, "Shop", |d| {
                create_project(d, "Shop", &model, ModelFormat::Tmdl).map_err(|e| e.to_string())?;
                if fail {
                    Err(format!("{}: no", d.display()))
                } else {
                    Ok(())
                }
            })
        };
        let e = make(true).unwrap_err().to_string();
        assert!(!e.contains(changes::STAGING), "{e}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let p = make(false).unwrap();
        assert_eq!(locate(&dir.join("Shop.pbip")).unwrap().root, p.root);
        assert!(dir.join(".gitignore").is_file());
        assert!(matches!(make(false), Err(Error::AlreadyExists(_))));
    }
}
