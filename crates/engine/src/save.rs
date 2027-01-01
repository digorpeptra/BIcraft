//! Saving: `file.save`, `file.save_as`, `project.new`. The writers live in the format crates
//! (`bicraft_tmsl::write`, `bicraft_pbip::{create_project, save_model, save_report}`); this
//! module picks the target, refuses to clobber existing projects, and updates the session only
//! after a write succeeded.
//!
//! Reports: `file.save` writes the report of a PBIP project when it has unsaved edits (as PBIR,
//! converting a legacy `report.json` project). A new project (`file.save_as`, `project.new`) gets
//! the open report, or the blank report `create_project` writes, which is then read back.
//!
//! Packages: `file.save` on an open PBIX/PBIT (and `file.save_as` to a `.pbix`/`.pbit` of the
//! same kind) writes the unsaved edits back into the package: the model through
//! `bicraft_pbix::write_model` (metadata-only edits for a PBIX, the TMSL text for a PBIT) when
//! it has edits, the report through `bicraft_pbix::write_report` (in the form the package holds:
//! PBIR parts or the legacy `Report/Layout`) when it has edits. Every other part keeps its bytes;
//! an unedited model keeps its compressed `DataModel` as is. The file is replaced atomically
//! (temporary sibling, then rename) and `file.save` keeps the previous file as `<name>.bak`
//! unless `backup` is false. Any error leaves the file as it was. A project's files are written in
//! one commit (`bicraft_pbip::save`), and no save writes over a file another program changed since
//! it was opened (`disk.rs`).

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use bicraft_env::changes::CommitError;
use bicraft_env::files::{MadeDirs, Replacement};
use bicraft_env::placed;
use bicraft_model::SemanticModel;
use bicraft_pbip::{ModelFormat, ReportFormat};
use bicraft_report::Report;
use serde_json::{Map, Value, json};

use crate::commands::{file_inspect, model, source_path};
use crate::diagram_layout::Beside;
use crate::disk;
use crate::edit::empty_model;
use crate::history::Outliving;
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::recovery::Recovery;
use crate::{Session, Source};

/// Suffix of the copy `file.save` keeps of the package it replaces.
const BACKUP_SUFFIX: &str = ".bak";

/// Where `file.save_as` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Pbip(ModelFormat),
    Bim,
}

fn format_name(t: Target) -> &'static str {
    match t {
        Target::Pbip(ModelFormat::Tmsl) => "pbip-tmsl",
        Target::Pbip(_) => "pbip-tmdl",
        Target::Bim => "bim",
    }
}

/// The extension of a file's name, in lower case.
pub(crate) fn extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
}

/// Writes `model` as TMSL to `path`, whole or not at all. `check` runs just before the file is replaced.
fn write_bim(path: &Path, model: &SemanticModel, check: Check<'_>) -> Result<(), String> {
    let text = bicraft_tmsl::write(model);
    let fail = |e: std::io::Error| not_saved(path, &e);
    let r = Replacement::begin(path).map_err(fail)?;
    r.file()
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(fail)?;
    let r = r.ready(None).map_err(fail)?;
    bicraft_env::pause::here("the file is written, to be replaced");
    check(r.temp_path())?;
    r.put().map_err(fail)?;
    bicraft_env::deadline::placed();
    Ok(())
}

/// A file that could not be written, and what became of it.
fn not_saved(path: &Path, e: &std::io::Error) -> String {
    format!(
        "{}: {}; nothing was saved",
        path.display(),
        bicraft_env::files::explain(e)
    )
}

/// `path` with `suffix` appended to its file name.
fn sibling(path: &Path, suffix: &str) -> Result<PathBuf, String> {
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("{}: not a file path", path.display()))?;
    Ok(path.with_file_name(format!("{file_name}{suffix}")))
}

/// Where `file.save` keeps the previous file (`<name>.bak`).
pub(crate) fn backup_path(path: &Path) -> Result<PathBuf, String> {
    sibling(path, BACKUP_SUFFIX)
}

/// A check of the written temporary file ([`replace_file_checked`]).
pub(crate) type Check<'a> = &'a dyn Fn(&Path) -> Result<(), String>;

/// `package` written to the temporary file that is to take the place of `path`. On a disk too full for it beside
/// the new part set aside there, the part goes to the memory, if there is room, and gives its place.
pub(crate) fn written_beside(
    path: &Path,
    package: &mut bicraft_opc::Package,
) -> Result<Replacement, bicraft_opc::Error> {
    use std::io::ErrorKind;
    let once = |package: &bicraft_opc::Package| {
        let r = Replacement::begin(path)?;
        let file = std::io::BufWriter::new(r.file()?);
        let out = package.write_with(file, &bicraft_opc::WriteOptions::default())?;
        out.into_inner().map_err(|e| e.into_error())?;
        Ok(r)
    };
    let full = |e: &bicraft_opc::Error| match e {
        bicraft_opc::Error::Io(e) => matches!(e.kind(), ErrorKind::StorageFull | ErrorKind::QuotaExceeded),
        _ => false,
    };
    match once(package) {
        Err(e) if full(&e) => {
            let part = package.get(bicraft_pbix::DATA_MODEL).map_or(0, |p| p.len());
            let part = usize::try_from(part).unwrap_or(usize::MAX);
            let room = bicraft_mem::global().reserve(bicraft_mem::Class::Io, part);
            match room.is_ok() && package.hold_set_aside().unwrap_or(false) {
                true => once(package),
                false => Err(e),
            }
        }
        r => r,
    }
}

/// Replaces (or creates) `path` with `package` through a temporary sibling and a rename, so a
/// failure never leaves a half-written file. With `backup`, the current file is first copied
/// there. On error the target is untouched and the temporary file removed.
///
/// The package is written straight to the temporary file, so a part left in the source file
/// (too large for memory, `bicraft_opc::Part::deferred`) is copied from there piece by piece;
/// afterwards such parts are pointed at the new file.
///
/// `check` runs on the written temporary file just before it replaces `path` (`model.refresh`
/// reopens it with bicraft's reader): an error there removes the temporary file and leaves
/// `path` untouched.
pub(crate) fn replace_file_checked(
    path: &Path,
    package: &mut bicraft_opc::Package,
    backup: Option<&Path>,
    check: Option<Check<'_>>,
) -> Result<(), String> {
    let fail = |e: std::io::Error| not_saved(path, &e);
    let r = written_beside(path, package).map_err(|e| match e {
        bicraft_opc::Error::Io(e) => fail(e),
        e => format!("{}: {e}; nothing was saved", path.display()),
    })?;
    let r = r.ready(backup).map_err(fail)?;
    bicraft_env::pause::here("the file is written, to be replaced");
    if let Some(check) = check {
        check(r.temp_path())?;
    }
    let written = bicraft_opc::FileSource::new(r.temp_path()).map_err(fail)?;
    r.put().map_err(fail)?;
    bicraft_env::deadline::placed();
    if package.has_deferred() {
        let source = written.renamed(path);
        package
            .rebind_deferred(std::sync::Arc::new(source))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

/// What a package save writes: the model when it has unsaved edits, the report when it has
/// unsaved edits. A part nobody edited keeps its bytes; in particular an unedited model keeps
/// its compressed `DataModel` part as is (no XPress9 round trip).
pub(crate) struct Built {
    package: bicraft_opc::Package,
    /// The model as it reads back (new measures get their generated lineage tags), when written.
    model: Option<SemanticModel>,
    /// The report as it reads back, and what changed, when written.
    report: Option<(Report, bicraft_pbix::ReportWrite)>,
    /// What reads changed data and could not be computed again, one sentence each.
    kept: Vec<String>,
}

/// The open package, its parts left in the file at `path` ([`bicraft_opc::Part::deferred`]) being those of
/// that file as it is now, when another program replaced it since it was opened: what the session
/// left there went with the file it read. `None`: they are still there.
fn parts_of_the_file_now(
    package: &bicraft_opc::Package,
    path: &Path,
) -> Result<Option<bicraft_opc::Package>, String> {
    let left = |p: &&bicraft_opc::Part| p.deferred.as_ref().is_some_and(|d| d.source.open().is_err());
    let Some(gone) = package.parts.iter().find(left) else {
        return Ok(None);
    };
    let lost = |why: String| {
        format!(
            "{}: {} was left in the file, which another program replaced or removed since it was opened, and \
             cannot be read from it now ({why}); nothing was saved",
            path.display(),
            gone.name
        )
    };
    let now = bicraft_opc::Package::open_deferring_large(
        path,
        &crate::sandbox::package_limits(),
        bicraft_pbix::DATA_MODEL,
        crate::preview::left_in_file_from(),
    )
    .map_err(|e| lost(e.to_string()))?;
    crate::sandbox::check_package(&now)?;
    let mut out = package.clone();
    for part in out.parts.iter_mut().filter(|p| left(&&**p)) {
        *part = now
            .get(&part.name)
            .cloned()
            .ok_or_else(|| lost("it has none".into()))?;
    }
    Ok(Some(out))
}

/// The warning of a save that wrote the rows of [`parts_of_the_file_now`].
fn rows_of_the_file_now(path: &Path) -> String {
    format!(
        "another program replaced {} since it was opened, and the rows this session read from it went with \
         it: your model and report were saved with the rows the file has now",
        path.display()
    )
}

/// How a save runs the sources of tables without stored rows: files under `data_root` only; what
/// it holds in memory is reserved in the session's pool.
fn sources(s: &Session) -> crate::pbix_struct::Load<'_> {
    crate::pbix_struct::Load {
        pool: Some(s.preview.memory_pool()),
        read: Some((&s.read_rows, &s.privacy)),
        told: s.writing.clone(),
        ..crate::pbix_struct::Load::files(s.data_root.as_deref())
    }
}

/// Builds the package with the session's unsaved edits written into it. Nothing is written to
/// disk.
#[cfg(test)]
pub(crate) fn build_package(
    package: &bicraft_opc::Package,
    model: Option<&SemanticModel>,
    report: Option<&Report>,
) -> Result<Built, String> {
    build_package_with(package, model, report, &crate::pbix_struct::Load::files(None))
}

/// [`build_package`] with how the sources of new tables run and the memory it reserves.
pub(crate) fn build_package_with(
    package: &bicraft_opc::Package,
    model: Option<&SemanticModel>,
    report: Option<&Report>,
    ld: &crate::pbix_struct::Load<'_>,
) -> Result<Built, String> {
    let (mut written, kept) = match model {
        Some(m) => crate::pbix_struct::write_model_with(package, m, ld)?,
        None => (package.clone(), Vec::new()),
    };
    let mut report_out = None;
    if let Some(r) = report {
        let (next, change) = bicraft_pbix::write_report(&written, r).map_err(|e| {
            let also = if model.is_some() {
                " (nothing was saved, the model edits neither)"
            } else {
                ""
            };
            format!("the report edits cannot be written into this package{also}: {e}")
        })?;
        let back = crate::turn::read_package(&next)
            .map_err(|e| format!("internal check failed: the written report does not read back: {e}"))?;
        written = next;
        report_out = Some((back, change));
    }
    let model_out = match model {
        Some(_) => Some(
            read_model(&written)
                .map_err(|e| format!("internal check failed: the written package does not read back: {e}"))?,
        ),
        None => None,
    };
    Ok(Built {
        package: written,
        model: model_out,
        report: report_out,
        kept,
    })
}

/// The model of `package`; of a large `DataModel`, only the metadata is decompressed.
pub(crate) fn read_model(package: &bicraft_opc::Package) -> Result<SemanticModel, String> {
    let large = package
        .get(bicraft_pbix::DATA_MODEL)
        .filter(|_| package.get(bicraft_pbix::DATA_MODEL_SCHEMA).is_none())
        .and_then(|p| crate::preview::open_ranged(p, None));
    match large {
        Some((store, sqlitedb)) => bicraft_pbix::model_from_sqlitedb(&sqlitedb, store.compatibility_level),
        None => bicraft_pbix::read_model(package),
    }
    .map_err(|e| e.to_string())
}

fn package_format(package: &bicraft_opc::Package) -> &'static str {
    match bicraft_pbix::inventory(package).kind {
        bicraft_pbix::Kind::Pbit => "pbit",
        bicraft_pbix::Kind::Pbix => "pbix",
        bicraft_pbix::Kind::Thin => "package",
    }
}

/// Whether a save writes the report: it has unsaved edits, or the unsaved model decides how it is
/// turned for Power BI Desktop.
fn writes_report(s: &Session) -> bool {
    s.report_dirty || (s.dirty && s.report.as_ref().is_some_and(crate::turn::follows_model))
}

/// The session's unsaved model and report, as its file holds it: what [`build_package`] writes.
/// `whole`: the model without unsaved edits too, for a package whose `DataModel` is another program's.
fn pending(s: &Session, whole: bool) -> (Option<&SemanticModel>, Option<Cow<'_, Report>>) {
    let model = s.model.as_ref().filter(|_| s.dirty || whole);
    let report = s.report.as_ref().filter(|_| writes_report(s));
    (model, report.map(|r| crate::turn::for_file(r, s.model.as_ref())))
}

/// Commits a written package to the session; returns the save's `model_saved` / `report_*`
/// fields.
fn adopt_package(s: &mut Session, path: PathBuf, built: Built, rows: Outliving) -> Map<String, Value> {
    let left = crate::history::outlived(s, rows);
    if let Some(m) = &built.model {
        crate::history::replacing(s, m, left);
    }
    s.source = Some(Source::Package {
        path,
        package: built.package,
    });
    let mut out = Map::new();
    out.insert("model_saved".into(), json!(built.model.is_some()));
    if let Some(m) = built.model {
        s.model = Some(m);
        s.model_error = None;
        s.dirty = false;
    }
    out.insert("report_saved".into(), json!(built.report.is_some()));
    out.insert("report_converted_to_pbir".into(), json!(false));
    if let Some((report, change)) = built.report {
        s.report = Some(report);
        s.report_error = None;
        s.report_dirty = false;
        out.insert("report_format".into(), json!(change.format));
        out.insert(
            "report_parts".into(),
            json!({
                "changed": change.changed.len(),
                "added": change.added.len(),
                "removed": change.removed.len(),
            }),
        );
        out.insert(
            "security_bindings_removed".into(),
            json!(change.security_bindings_removed),
        );
    }
    out
}

fn save_warnings(built: &Built) -> Vec<String> {
    let mut warnings = built.kept.clone();
    if built
        .report
        .as_ref()
        .is_some_and(|(_, c)| c.security_bindings_removed)
    {
        warnings.push(
            "SecurityBindings was removed: it seals the report parts of the last Desktop save and no \
             longer matches them; Desktop opens the file without it and writes a new one when it saves"
                .to_string(),
        );
    }
    warnings
}

/// `file.save` for an open PBIX/PBIT.
fn save_package(
    s: &mut Session,
    backup: bool,
    journal: &RefCell<Recovery>,
    overwrite: bool,
) -> Result<Value, String> {
    if s.dirty && s.model.is_none() {
        model(s)?;
    }
    let Some(source @ Source::Package { path, package }) = s.source.as_ref() else {
        return Err("no package is open".into());
    };
    if crate::workbook_import::is_workbook(path) {
        return Err(crate::workbook_import::save_refused(path));
    }
    let now = parts_of_the_file_now(package, path)?;
    let (m, r) = pending(s, now.is_some());
    let marked = m.map(|m| crate::newest_rows::marked_for_file(s, m));
    let m = marked.as_ref();
    let mut built = crate::server_limits::stoppable(|| {
        crate::history::numbered(s, || {
            build_package_with(now.as_ref().unwrap_or(package), m, r.as_deref(), &sources(s))
        })
    })?;
    crate::diagram_layout::put_in_package(s, &mut built.package);
    crate::editor_settings::put_in_package(s, &mut built.package)?;
    let seen = s.disk.as_ref().filter(|_| !overwrite);
    // the file holds all of it already: a large one is not copied to be the same, nor is the version before
    // it, kept as its backup, lost for that
    let known = seen.is_some_and(|seen| seen.identity_of(source).is_some());
    let unchanged = known
        && now.is_none()
        && built.model.is_none()
        && built.report.is_none()
        && built.package == *package
        && disk::check(seen, source)? == disk::State::Same;
    let bak = if backup && !unchanged {
        Some(sibling(path, BACKUP_SUFFIX)?)
    } else {
        None
    };
    // the tables stay as they are stored: what they were read from still says when to run their queries again
    let read_from = if !unchanged && now.is_none() && built.model.is_none() {
        crate::refresh_kept::entries(s, path)
    } else {
        Vec::new()
    };
    let gone = Cell::new(false);
    let rows = RefCell::new(Outliving::default());
    let written = built.model.take();
    let check = |tmp: &Path| {
        *rows.borrow_mut() = crate::history::outliving(s, written.as_ref());
        gone.set(disk::check(seen, source)? == disk::State::Gone);
        note_file(journal, tmp);
        Ok(())
    };
    if !unchanged {
        replace_file_checked(path, &mut built.package, bak.as_deref(), Some(&check))?;
    }
    built.model = written;
    let rows = rows.into_inner();
    let mut warnings = save_warnings(&built);
    warnings.extend(now.map(|_| rows_of_the_file_now(path)));
    if gone.get() {
        warnings.push(disk::written_again(source));
    }
    let path = path.clone();
    warnings.extend(crate::dax_queries::save(s)?);
    let mut out = Map::new();
    out.insert("saved".into(), json!(path.display().to_string()));
    out.insert("format".into(), json!(package_format(&built.package)));
    out.insert("backup".into(), json!(bak.map(|b| b.display().to_string())));
    out.insert("unchanged".into(), json!(unchanged));
    out.insert("warnings".into(), json!(warnings));
    out.extend(adopt_package(s, path.clone(), built, rows));
    if !read_from.is_empty() {
        crate::refresh_kept::remember(s, &path, read_from);
    }
    Ok(Value::Object(out))
}

/// Notes in the recovery journal that the file `tmp` is about to take its place.
fn note_file(journal: &RefCell<Recovery>, tmp: &Path) {
    if let Ok(m) = std::fs::metadata(tmp) {
        let file = json!({"size": m.len(), "mtime_ms": crate::recovery::mtime_ms(&m)});
        crate::recovery::note_saving(&mut journal.borrow_mut(), file);
    }
}

/// `file.save_as` to a `.pbix`/`.pbit`: the open package of the same kind, with the unsaved
/// model and report edits written into it, saved under a new name.
fn save_package_as(s: &mut Session, path: PathBuf, ext: &str, overwrite: bool) -> Result<Value, String> {
    let Some(Source::Package { package, .. }) = s.source.as_ref() else {
        return Err(format!(
            "saving as .{ext} needs an open .{ext}: the model is written into that package (file.save_as \
             does not build a PBIX or PBIT from scratch); use a .pbip or .bim target"
        ));
    };
    let kind = package_format(package);
    if kind != ext {
        return Err(format!(
            "the open file is a {kind}, so it can only be saved as a .{kind} (converting between PBIX and \
             PBIT is not supported by file.save_as)"
        ));
    }
    if path.is_dir() {
        return Err(format!("{} is a folder", path.display()));
    }
    if path.exists() && !overwrite {
        return Err(format!(
            "{} already exists; pass \"overwrite\": true to replace it",
            path.display()
        ));
    }
    if s.dirty && s.model.is_none() {
        model(s)?;
    }
    let Some(Source::Package { path: from, package }) = s.source.as_ref() else {
        return Err("no package is open".into());
    };
    let now = parts_of_the_file_now(package, from)?;
    let (m, r) = pending(s, now.is_some());
    let marked = m.map(|m| crate::newest_rows::marked_for_file(s, m));
    let m = marked.as_ref();
    let mut built = crate::server_limits::stoppable(|| {
        crate::history::numbered(s, || {
            build_package_with(now.as_ref().unwrap_or(package), m, r.as_deref(), &sources(s))
        })
    })?;
    crate::diagram_layout::put_in_package(s, &mut built.package);
    crate::editor_settings::put_in_package(s, &mut built.package)?;
    let _made = create_dir(path.parent().unwrap_or(Path::new("")))?;
    let rows = RefCell::new(Outliving::default());
    let written = built.model.take();
    let check = |_: &Path| {
        *rows.borrow_mut() = crate::history::outliving(s, written.as_ref());
        Ok(())
    };
    replace_file_checked(&path, &mut built.package, None, Some(&check))?;
    built.model = written;
    let rows = rows.into_inner();
    let mut warnings = save_warnings(&built);
    warnings.extend(now.map(|_| rows_of_the_file_now(from)));
    let mut out = Map::new();
    out.insert("saved".into(), json!(path.display().to_string()));
    out.insert("format".into(), json!(kind));
    out.insert("warnings".into(), json!(warnings));
    out.extend(adopt_package(s, path, built, rows));
    Ok(Value::Object(out))
}

/// Adds `w` to the result's `warnings`.
fn push_warning(out: &mut Value, w: String) {
    let Some(o) = out.as_object_mut() else { return };
    let list = o.entry("warnings").or_insert_with(|| json!([]));
    if let Some(a) = list.as_array_mut() {
        a.push(json!(w));
    } else {
        *list = json!([w]);
    }
}

/// A project name becomes file and folder names: it must be valid on Windows, Linux and macOS.
fn check_project_name(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.ends_with(['.', ' '])
        || name.starts_with(' ')
        || name.chars().count() > 200
        || name.chars().any(bicraft_env::names::refused)
        || bicraft_env::files::is_device_name(name)
    {
        return Err(format!(
            "`{name}` cannot be a project name: it becomes file names, so it must be a valid file name \
             on Windows and Linux"
        ));
    }
    Ok(())
}

/// Refuses to create a project over an existing one.
pub(crate) fn check_project_free(dir: &Path, name: &str) -> Result<(), String> {
    for item in [
        format!("{name}.pbip"),
        format!("{name}.SemanticModel"),
        format!("{name}.Report"),
    ] {
        let path = dir.join(&item);
        if path.exists() {
            return Err(format!(
                "{} already exists; open that project and use file.save, or pick another name",
                path.display()
            ));
        }
    }
    Ok(())
}

/// Makes the folder of a new file, gone again when dropped before the file is there.
fn create_dir(dir: &Path) -> Result<MadeDirs, String> {
    if dir.as_os_str().is_empty() {
        return Ok(MadeDirs::default());
    }
    bicraft_env::files::create_dirs(dir).map_err(|e| format!("{}: {e}", dir.display()))
}

/// Creates the project, whole or not at all, with `report` (else the blank report, read back), the
/// diagram and the editor settings; returns the session source for it.
fn create_project(
    dir: &Path,
    name: &str,
    model: &SemanticModel,
    format: ModelFormat,
    report: Option<&Report>,
    diagram: Option<&str>,
    editor: Option<&str>,
) -> Result<(Source, NewReport), String> {
    check_project_name(name)?;
    check_project_free(dir, name)?;
    // Legacy-only keys are translated or dropped, never written (convert.rs).
    let mut converted = false;
    let report = report.map(|r| {
        let (r, _) = crate::convert::pbir_form(r);
        converted = matches!(r, Cow::Owned(_));
        crate::turn::for_file(&r, Some(model)).into_owned()
    });
    let project = bicraft_pbip::create_whole(dir, name, |d| {
        let project = bicraft_pbip::create_project(d, name, model, format).map_err(|e| e.to_string())?;
        let rest = bicraft_pbip::Save {
            report: report.as_ref(),
            diagram: diagram.map_or_else(Default::default, bicraft_pbip::Beside::Write),
            editor: editor.map_or_else(Default::default, bicraft_pbip::Beside::Write),
            ..Default::default()
        };
        bicraft_pbip::save(&project, &rest, &mut |_| Ok(())).map_err(|e| e.to_string())
    })
    .map_err(|e| format!("the project was not created: {e}"))?;
    bicraft_env::deadline::placed();
    let new_report = match report {
        Some(_) if !converted => NewReport::Written,
        _ => NewReport::Read(
            crate::turn::read_project(&project)
                .map(Box::new)
                .map_err(|e| e.to_string()),
        ),
    };
    let path = dir.join(format!("{name}.pbip"));
    Ok((Source::Project { path, project }, new_report))
}

/// What a new project does not keep of `report`, said.
fn said_of(report: &Report) -> Vec<String> {
    let (form, dropped) = crate::convert::pbir_form(report);
    crate::convert::pbir_warnings(report, &form, &dropped)
}

/// What happens to the report of a project that `file.save_as` / `project.new` just created.
enum NewReport {
    /// The session's report was written into it.
    Written,
    /// The session had none, or a legacy one: the report on disk, as read back (or why it cannot be
    /// read).
    Read(Result<Box<Report>, String>),
}

/// Commits a new project's report state to the session.
fn adopt_report(s: &mut Session, report: NewReport) {
    match report {
        NewReport::Written => {}
        NewReport::Read(Ok(r)) => {
            s.report = Some(*r);
            s.report_error = None;
        }
        NewReport::Read(Err(e)) => {
            s.report = None;
            s.report_error = Some(e);
        }
    }
    s.report_dirty = false;
}

/// Runs a save with the command's `data_root` (when given) as the session's data root; it stays
/// set only when the save succeeds.
fn with_data_root(
    s: &mut Session,
    p: &Value,
    run: fn(&mut Session, &Value) -> Result<Value, String>,
) -> Result<Value, String> {
    let Some(root) = crate::datasrc::data_root_param(p)? else {
        return run(s, p);
    };
    let rest = crate::datasrc::without_data_root(p);
    let before = std::mem::replace(&mut s.data_root, root);
    let out = run(s, &rest);
    if out.is_err() {
        s.data_root = before;
    }
    out
}

pub(crate) fn file_save(s: &mut Session, p: &Value) -> Result<Value, String> {
    // a BIcraft visual the edited report no longer uses leaves with its package (ROADMAP M12.4)
    let ends = bicraft_env::deadline::here();
    let shown = crate::preview::before_save(s, p);
    let before = crate::builtin_visuals::drop_unused(s);
    let (saved, files) =
        placed::during(|| kept_unless_saved(s, before, |s| with_data_root(s, p, file_save_inner)));
    if let (Ok(_), Some(shown)) = (&saved, shown) {
        crate::preview::after_save(s, shown);
    }
    bicraft_env::pause::here("the project is let go, saved");
    // (a save that wrote some of its files, and was refused the others, knows them for its own)
    if saved.is_ok() || !files.is_empty() {
        disk::wrote(s, &files);
    }
    let mut out = saved?;
    let (rows, files) = placed::during(|| crate::fetched::write_down(s, ends));
    for w in rows {
        push_warning(&mut out, w);
    }
    disk::wrote(s, &files);
    warn_direction(s, &mut out);
    Ok(out)
}

/// Says in the result of a save that Power BI Desktop shows the visuals read from right to left
/// the other way or, for a file written turned for it, which parts it leaves so (`not_turned`, G256);
/// nothing for a `.bim`, which holds no report.
fn warn_direction(s: &Session, out: &mut Value) {
    if matches!(s.source, Some(Source::Bim { .. })) {
        return;
    }
    if let Some(w) = crate::direction::save_warning(s) {
        push_warning(out, w);
    }
    if s.report.as_ref().is_some_and(crate::turn::on) && !crate::convert::source_is_legacy(s) {
        let (count, left) = crate::turn_left::of(s);
        for w in crate::turn_left::warnings(count, &left) {
            push_warning(out, w);
        }
        if !left.is_empty()
            && let Some(o) = out.as_object_mut()
        {
            o.insert("not_turned".into(), crate::turn_left::json(&left));
        }
    }
}

/// `save`, after which the report is `before` again when it failed or was cancelled.
fn kept_unless_saved(
    s: &mut Session,
    before: Option<Report>,
    save: impl FnOnce(&mut Session) -> Result<Value, String>,
) -> Result<Value, String> {
    let saved = save(s);
    if saved.is_err() && before.is_some() {
        s.report = before;
    }
    saved
}

/// Whether `file.save_as` with `p` makes a new project whose model is in TMDL; `None`: it makes no project, or
/// one that cannot be made there.
fn new_project_in_tmdl(p: &Value) -> Option<bool> {
    let path = PathBuf::from(p.get("path")?.as_str()?);
    let tmdl = match p
        .get("format")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
    {
        Some(f) if f == "pbip-tmsl" => false,
        Some(f) if f == "pbip-tmdl" || f == "pbip" => true,
        Some(_) => return None,
        None if matches!(extension(&path).as_deref(), None | Some("pbip")) => true,
        None => return None,
    };
    let (dir, name) = crate::convert::project_target(&path).ok()?;
    check_project_free(&dir, &name).ok()?;
    Some(tmdl)
}

pub(crate) fn file_save_as(s: &mut Session, p: &Value) -> Result<Value, String> {
    let ends = bicraft_env::deadline::here();
    // `cache: false` asks for a project without data
    let rows = crate::kept_data::to_carry(s).filter(|_| p.get("cache") != Some(&Value::Bool(false)));
    // (made before the project is: a save that is cancelled meanwhile has done nothing)
    let ready = match (&rows, new_project_in_tmdl(p)) {
        (Some(rows), Some(tmdl)) => crate::kept_data::make_ready(s, rows, tmdl)?,
        _ => None,
    };
    let shown = crate::preview::before_save(s, p);
    let before = crate::builtin_visuals::drop_unused(s);
    let (saved, files) =
        placed::during(|| kept_unless_saved(s, before, |s| with_data_root(s, p, file_save_as_inner)));
    let mut out = saved?;
    if let Some(shown) = shown {
        crate::preview::after_save(s, shown);
    }
    bicraft_env::pause::here("the project is let go, saved");
    disk::wrote_new(s, &files);
    let (_, files) = placed::during(|| rows_and_tabs(s, p, rows, ready, ends, &mut out));
    disk::wrote(s, &files);
    warn_direction(s, &mut out);
    Ok(out)
}

/// What `file.save_as` with `p` writes beside the model and the report it has just saved.
fn rows_and_tabs(
    s: &mut Session,
    p: &Value,
    rows: Option<crate::kept_data::Carried>,
    ready: Option<crate::kept_data::Ready>,
    ends: bicraft_env::deadline::Ends,
    out: &mut Value,
) {
    if let Some(from) = rows {
        for w in crate::kept_data::carry(s, &from, ready) {
            push_warning(out, w);
        }
    }
    if p.get("cache") != Some(&Value::Bool(false)) {
        for w in crate::fetched::write_down(s, ends) {
            push_warning(out, w);
        }
    }
    // The new file holds its own data (or none): an explicit cache_abf belonged to the old one.
    s.cache_abf = None;
    // a new project gets the DAX query tabs (a project saved under another name included)
    for w in crate::dax_queries::into_new_project(s) {
        push_warning(out, w);
    }
}

fn file_save_inner(s: &mut Session, p: &Value) -> Result<Value, String> {
    // the journal notes the save while the session's model and report are being written
    let journal = RefCell::new(std::mem::take(&mut s.recovery));
    let out = file_save_noted(s, p, &journal);
    s.recovery = journal.into_inner();
    out
}

fn file_save_noted(s: &mut Session, p: &Value, journal: &RefCell<Recovery>) -> Result<Value, String> {
    allow(p, &["backup", "overwrite"])?;
    let backup = opt_bool(p, "backup")?.unwrap_or(true);
    let overwrite = opt_bool(p, "overwrite")?.unwrap_or(false);
    if let Some(source) = s.source.as_ref()
        && !overwrite
    {
        // checked again when all is written, just before the file is replaced
        disk::check_between_saves(s.disk.as_ref(), source)?;
    }
    if matches!(s.source, Some(Source::Package { .. })) {
        return save_package(s, backup, journal, overwrite);
    }
    if s.source.is_none() && s.report.is_none() {
        model(s)?;
    }
    let source = s
        .source
        .as_ref()
        .ok_or("the model has not been saved yet: use file.save_as {path} or project.new {dir, name}")?;
    let mut warnings = Vec::new();
    let mut report_saved = false;
    let mut converted = false;
    // the project as it was just before it was written, where that is not what this session read last
    let before = RefCell::new(None);
    let format = match source {
        Source::Package { .. } => return save_package(s, backup, journal, overwrite),
        Source::Project { project, .. } => {
            let report = s.report.as_ref().filter(|_| writes_report(s));
            let long = crate::paths::project_long_paths(project, s.model.as_ref(), report);
            if let Some((message, _)) = crate::paths::describe(&long) {
                warnings.push(message);
            }
            // (the query tabs of a report over a published model are saved without either)
            if s.model.is_none() && report.is_none() && !crate::dax_queries::unsaved(s) {
                model(s)?;
            }
            let diagram = crate::diagram_layout::to_write(s);
            let editor = crate::editor_settings::to_write(s);
            let mut written = None;
            if let Some(r) = report {
                let (form, dropped) = crate::convert::pbir_form(r);
                warnings.extend(crate::convert::pbir_warnings(r, &form, &dropped));
                written = Some(crate::turn::for_file(&form, s.model.as_ref()).into_owned());
                report_saved = true;
                converted = project.report_format != ReportFormat::Pbir;
            }
            let save = bicraft_pbip::Save {
                model: s.model.as_ref(),
                report: written.as_ref(),
                diagram: diagram.in_project(),
                editor: editor.in_project(),
                dax_queries: s.dax_queries.dirty.then_some(&s.dax_queries.queries),
                tmdl_scripts: (s.tmdl_scripts.dirty && bicraft_pbip::keeps_tmdl_scripts(project))
                    .then_some(&s.tmdl_scripts.queries),
            };
            bicraft_pbip::save(project, &save, &mut |files| {
                if !overwrite {
                    disk::check(s.disk.as_ref(), source)?;
                }
                if overwrite || s.disk.is_none() {
                    *before.borrow_mut() = disk::Seen::now(source);
                }
                crate::recovery::note_saving(&mut journal.borrow_mut(), disk::noted(files));
                Ok(())
            })
            .map_err(|e| match e {
                bicraft_pbip::Error::Write(
                    CommitError::Refused(_) | CommitError::Partly(..) | CommitError::Unfinished(..),
                ) => e.to_string(),
                // a file taken away by a program that waits for nobody (Git, Power BI Desktop) while its folder
                // was read here: what is told is that the project changed
                e => match disk::check_between_saves(s.disk.as_ref().filter(|_| !overwrite), source) {
                    Err(changed) => changed,
                    Ok(_) if matches!(e, bicraft_pbip::Error::Write(_)) => format!("{e}; nothing was saved"),
                    Ok(_) => e.to_string(),
                },
            })?;
            bicraft_env::deadline::placed();
            match project.model_format {
                ModelFormat::Tmsl => "pbip-tmsl",
                _ => "pbip-tmdl",
            }
        }
        Source::Bim { path } => {
            let seen = s.disk.as_ref().filter(|_| !overwrite);
            let gone = Cell::new(false);
            let check = |tmp: &Path| {
                gone.set(disk::check(seen, source)? == disk::State::Gone);
                note_file(journal, tmp);
                Ok(())
            };
            write_bim(path, model(s)?, &check)?;
            if gone.get() {
                warnings.push(disk::written_again(source));
            }
            if matches!(crate::diagram_layout::to_write(s), Beside::Write(_)) {
                warnings
                    .push("a model.bim holds no model diagram: the moved tables are not saved".to_string());
            }
            warnings.extend(crate::editor_settings::lost_in_bim(s));
            if s.report_dirty && s.report.is_some() {
                warnings.push(
                    "a model.bim holds no report: the report edits are not saved (use file.save_as to a .pbip)"
                        .to_string(),
                );
            }
            "bim"
        }
    };
    let path = source_path(source).display().to_string();
    if let Some(before) = before.into_inner() {
        s.disk = Some(before);
    }
    if converted && let Some(Source::Project { project, .. }) = s.source.as_mut() {
        project.report_format = ReportFormat::Pbir;
    }
    if let Some(m) = s.model.as_mut() {
        s.dirty = false;
        if format == "pbip-tmdl" {
            warnings.extend(crate::convert::tmdl_form(m));
        }
    }
    if report_saved {
        s.report_dirty = false;
    }
    if let Some(Source::Project { project, .. }) = &s.source {
        s.dax_queries.dirty = false;
        if bicraft_pbip::keeps_tmdl_scripts(project) {
            s.tmdl_scripts.dirty = false;
        }
    }
    warnings.extend(crate::dax_queries::save(s)?);
    Ok(json!({
        "saved": path,
        "format": format,
        "report_saved": report_saved,
        "report_converted_to_pbir": converted,
        "warnings": warnings,
    }))
}

fn file_save_as_inner(s: &mut Session, p: &Value) -> Result<Value, String> {
    // Conversions to another kind of file (and legacy → PBIR) live in convert.rs.
    let p = &match crate::convert::save_as(s, p)? {
        crate::convert::Route::Done(out) => return Ok(out),
        crate::convert::Route::Default(p) => p,
    };
    allow(p, &["path", "format", "overwrite", "strict"])?;
    let strict = opt_bool(p, "strict")?.unwrap_or(false);
    let mut long_paths = None;
    let path = PathBuf::from(str_param(p, "path")?);
    let overwrite = opt_bool(p, "overwrite")?.unwrap_or(false);
    let ext = extension(&path);
    if let Some(ext @ ("pbix" | "pbit")) = ext.as_deref() {
        if opt_str(p, "format")?.is_some() {
            return Err(format!("`format` does not apply to a .{ext} target"));
        }
        return save_package_as(s, path, ext, overwrite);
    }
    let target = match opt_str(p, "format")? {
        Some(f) if f.eq_ignore_ascii_case("pbip-tmdl") || f.eq_ignore_ascii_case("pbip") => {
            Target::Pbip(ModelFormat::Tmdl)
        }
        Some(f) if f.eq_ignore_ascii_case("pbip-tmsl") => Target::Pbip(ModelFormat::Tmsl),
        Some(f) if f.eq_ignore_ascii_case("bim") => Target::Bim,
        Some(f) => {
            return Err(format!(
                "unknown format `{f}` (expected pbip-tmdl, pbip-tmsl or bim)"
            ));
        }
        None => match ext.as_deref() {
            Some("bim") => Target::Bim,
            None | Some("pbip") => Target::Pbip(ModelFormat::Tmdl),
            Some(other) => {
                return Err(format!(
                    "cannot tell the format of `.{other}`: use a .pbip or .bim path, or pass `format`"
                ));
            }
        },
    };
    let model = model(s)?;
    let mut warnings = Vec::new();
    let versioned = match target {
        Target::Pbip(_) => crate::convert::with_source_version(model),
        _ => None,
    };
    let model = versioned.as_ref().unwrap_or(model);
    let mut new_report = None;
    let held_report = s.report.is_some();
    let source = match target {
        Target::Bim => {
            if path.is_dir() {
                return Err(format!("{} is a folder", path.display()));
            }
            if path.exists() && !overwrite {
                return Err(format!(
                    "{} already exists; pass \"overwrite\": true to replace it",
                    path.display()
                ));
            }
            let _made = create_dir(path.parent().unwrap_or(Path::new("")))?;
            write_bim(&path, model, &|_| Ok(()))?;
            if matches!(crate::diagram_layout::to_write(s), Beside::Write(_)) {
                warnings
                    .push("a model.bim holds no model diagram: the moved tables were not saved".to_string());
            }
            warnings.extend(crate::editor_settings::lost_in_bim(s));
            if s.report.is_some() {
                warnings.push(
                    "a model.bim holds no report: the report was not saved (save to a .pbip to keep it)"
                        .to_string(),
                );
            }
            Source::Bim { path }
        }
        Target::Pbip(format) => {
            let name = path
                .file_stem()
                .and_then(|n| n.to_str())
                .ok_or("`path` names no file: give the project to write, e.g. folder/Sales.pbip")?;
            let dir = path.parent().unwrap_or(Path::new(""));
            let dir = if dir.as_os_str().is_empty() {
                Path::new(".")
            } else {
                dir
            };
            if let Some(server) = s.server_config() {
                server.check_project_target(dir, name)?;
            }
            if let Some((message, details)) =
                check_new_project_paths(dir, name, model, format, s.report.as_ref(), strict)?
            {
                warnings.push(message);
                long_paths = Some(details);
            }
            if let Some(r) = &s.report {
                warnings.extend(said_of(r));
            }
            // written in the project's form, which the session keeps
            let editor = editor_for_project(s)?;
            let (source, report) = create_project(
                dir,
                name,
                model,
                format,
                s.report.as_ref(),
                s.diagram_layout.as_deref(),
                editor.as_deref(),
            )?;
            new_report = Some(report);
            if editor.is_some() {
                s.editor_settings = editor;
            }
            source
        }
    };
    let saved = source_path(&source).display().to_string();
    if versioned.is_some() {
        warnings.push(crate::convert::VERSION_ADDED.to_string());
        s.model = versioned;
    }
    if target == Target::Pbip(ModelFormat::Tmdl)
        && let Some(m) = s.model.as_mut()
    {
        warnings.extend(crate::convert::tmdl_form(m));
    }
    s.source = Some(source);
    s.model_error = None;
    s.dirty = false;
    let report_saved = new_report.is_some() && held_report;
    if let Some(r) = new_report {
        adopt_report(s, r);
    }
    let mut out = json!({
        "saved": saved,
        "format": format_name(target),
        "report_saved": report_saved,
        "warnings": warnings,
    });
    if let (Some(details), Some(o)) = (long_paths, out.as_object_mut()) {
        o.insert("long_paths".into(), details);
    }
    Ok(out)
}

/// The session's editor settings in a project's form (a PBIX's Settings part has another).
fn editor_for_project(s: &Session) -> Result<Option<String>, String> {
    s.editor_settings
        .as_deref()
        .map(crate::editor_settings::for_project)
        .transpose()
}

pub(crate) fn project_new(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["dir", "name", "format", "strict", "culture", "page"])?;
    let strict = opt_bool(p, "strict")?.unwrap_or(false);
    let dir = PathBuf::from(str_param(p, "dir")?);
    let name = str_param(p, "name")?;
    let format = match opt_str(p, "format")? {
        None => ModelFormat::Tmdl,
        Some(f) if f.eq_ignore_ascii_case("tmdl") => ModelFormat::Tmdl,
        Some(f) if f.eq_ignore_ascii_case("tmsl") || f.eq_ignore_ascii_case("bim") => ModelFormat::Tmsl,
        Some(f) => return Err(format!("unknown format `{f}` (expected tmdl or tmsl)")),
    };
    check_project_name(name)?;
    if let Some(server) = s.server_config() {
        server.check_project_target(&dir, name)?;
    }
    let culture = opt_str(p, "culture")?.unwrap_or("en-US");
    if bicraft_locale::Locale::find(culture).is_none() {
        return Err(format!(
            "`culture`: BIcraft does not know the culture `{culture}`"
        ));
    }
    let model = match (&s.model, &s.source) {
        (Some(m), _) => m.clone(),
        (None, None) => empty_model(name, culture),
        (None, Some(_)) => {
            let why = s.model_error.as_deref().unwrap_or("no model");
            return Err(format!(
                "the open file's model cannot be read ({why}); run model.new first to start an empty project"
            ));
        }
    };
    let path_warning = check_new_project_paths(&dir, name, &model, format, s.report.as_ref(), strict)?;
    let said = s.report.as_ref().map_or_else(Vec::new, said_of);
    // the blank report's page, by the name asked for
    let blank = match (opt_str(p, "page")?, &s.report) {
        (Some(page), None) if !page.trim().is_empty() => {
            let mut r = bicraft_pbip::blank_report(&bicraft_pbip::ProjectIds::random().page_name);
            for first in &mut r.pages {
                first.display_name = page.to_string();
            }
            Some(r)
        }
        _ => None,
    };
    let report = s.report.as_ref().or(blank.as_ref());
    // A model read from a PBIX keeps engine spellings that TMSL/TMDL do not accept.
    let editor = editor_for_project(s)?;
    let (made, files) = placed::during(|| {
        let diagram = s.diagram_layout.as_deref();
        create_project(&dir, name, &model, format, report, diagram, editor.as_deref())
    });
    let (source, mut report) = made?;
    if editor.is_some() {
        s.editor_settings = editor;
    }
    let rows = crate::kept_data::to_carry(s);
    // the session had none: it takes the one written, as it reads back
    if let (Some(_), Source::Project { project, .. }) = (&blank, &source) {
        let read = crate::turn::read_project(project);
        report = NewReport::Read(read.map(Box::new).map_err(|e| e.to_string()));
    }
    s.source = Some(source);
    s.cache_abf = None;
    s.model = Some(model);
    s.model_error = None;
    s.dirty = false;
    adopt_report(s, report);
    bicraft_env::pause::here("the project is let go, saved");
    disk::wrote_new(s, &files);
    let (kept, files) = placed::during(|| {
        let mut kept = rows.map_or_else(Vec::new, |from| crate::kept_data::carry(s, &from, None));
        kept.extend(crate::dax_queries::into_new_project(s));
        kept
    });
    disk::wrote(s, &files);
    let mut out = file_inspect(s, &Value::Null)?;
    if let (Some((message, details)), Some(o)) = (path_warning, out.as_object_mut()) {
        o.insert("warnings".into(), json!([message]));
        o.insert("long_paths".into(), details);
    }
    for w in said.into_iter().chain(kept) {
        push_warning(&mut out, w);
    }
    warn_direction(s, &mut out);
    Ok(out)
}

/// MAX_PATH guard for a project about to be created: an error with `strict`, else a warning.
fn check_new_project_paths(
    dir: &Path,
    name: &str,
    model: &SemanticModel,
    format: ModelFormat,
    report: Option<&Report>,
    strict: bool,
) -> Result<Option<(String, Value)>, String> {
    let files = crate::paths::project_files(name, model, format, report);
    let long = crate::paths::long_paths(dir, files.iter().map(String::as_str));
    match crate::paths::describe(&long) {
        Some((message, _)) if strict => Err(format!("{message} (nothing was written)")),
        other => Ok(other),
    }
}
