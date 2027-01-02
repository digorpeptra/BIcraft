//! The three-way merge of a whole PBIP project (`file.merge` on project folders, `docs/dev/diff.md`,
//! "Merging a project"): every file of the model and the report, a renamed table followed to its
//! new file, a deleted page or visual taken as one object, and the result checked.
//! Role: merge pbip tmdl tmsl report
//!
//! The project is merged in memory, three ways at once: with ours' side of every conflict, with
//! theirs', and with both between git's markers. The first (or the second, when asked) is what is
//! read and checked; nothing is written before all of it is known.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use bicraft_env::changes::Changes;
use bicraft_env::files::{TMP_SUFFIX, WAIT, lock_shared};
use bicraft_env::names;
use bicraft_pbip::{ModelFormat, Project, ReportFormat};
use serde_json::{Value, json};

use crate::Session;
use crate::merge::{Bytes, Keep, OnConflict, Ways, merge_texts};
use crate::merge_check::{Content, introduced};
use crate::merge_names::{self, Files, Places, Side};

/// Most files read in one version.
const MAX_FILES: usize = 100_000;
/// Most bytes read in one version.
const MAX_BYTES: u64 = 2 << 30;
/// Deepest folder read.
const MAX_DEPTH: usize = 24;

/// The names of a project's items in its folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Items {
    pbip: Option<String>,
    model: Option<String>,
    report: Option<String>,
}

struct Version {
    root: PathBuf,
    items: Items,
    model: ModelFormat,
    report: ReportFormat,
    files: Files,
    /// What became of a save of it that was interrupted.
    interrupted: Option<String>,
}

/// What `file.merge` answers for a project.
pub(crate) struct Outcome {
    pub conflicts: Vec<Value>,
    pub problems: Vec<Value>,
    /// What the merge changes in ours' files.
    pub changes: Vec<Value>,
    /// The names one side changed that the other's formulas and fields follow.
    pub followed: Vec<Value>,
    /// What was checked, when it reads.
    pub content: Option<Content>,
}

/// Whether `path` names a project: its folder, one of its item folders, or its `.pbip` file.
pub(crate) fn is_project(path: &str) -> bool {
    let p = Path::new(path);
    p.is_dir() || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("pbip"))
}

fn name_of(p: &Path) -> Option<String> {
    p.file_name().and_then(|n| n.to_str()).map(str::to_string)
}

/// Reads one version, its items under the names `ours` gives them.
fn load(s: &Session, what: &str, path: &str, ours: Option<&Items>) -> Result<Version, String> {
    let given = Path::new(path);
    let interrupted = bicraft_pbip::finish_interrupted_save(given)
        .map_err(|e| format!("{what}: {e}"))?
        .map(|done| crate::disk::interrupted(&done).1);
    let project = bicraft_pbip::locate(given).map_err(|e| format!("{what}: {e}"))?;
    if project.semantic_model.is_none() && project.report.is_none() {
        return Err(format!(
            "{what}: no .SemanticModel or .Report folder found at {path}"
        ));
    }
    if let Some(server) = s.server_config() {
        server.check_project(&project)?;
    }
    // no save of another process in the middle of the reading
    let _reading = lock_shared(&project.root, WAIT).map_err(|e| format!("{what}: {path}: {e}"))?;
    let items = Items {
        pbip: pbip_file(given, &project),
        model: project.semantic_model.as_deref().and_then(name_of),
        report: project.report.as_deref().and_then(name_of),
    };
    let named = |own: &Option<String>, ours: Option<&Option<String>>| -> Option<String> {
        own.as_ref()?;
        ours.cloned().flatten().or_else(|| own.clone())
    };
    let mut files = Files::new();
    let mut total = 0u64;
    if let (Some(own), Some(name)) = (&items.pbip, named(&items.pbip, ours.map(|o| &o.pbip))) {
        read_file(&project.root.join(own), name, &mut files, &mut total)?;
    }
    for (dir, name) in [
        (
            &project.semantic_model,
            named(&items.model, ours.map(|o| &o.model)),
        ),
        (&project.report, named(&items.report, ours.map(|o| &o.report))),
    ] {
        if let (Some(dir), Some(name)) = (dir, name) {
            walk(dir, &name, 0, &mut files, &mut total)?;
        }
    }
    Ok(Version {
        root: project.root,
        items,
        model: project.model_format,
        report: project.report_format,
        files,
        interrupted,
    })
}

/// The `.pbip` file given, or the one named like an item folder.
fn pbip_file(given: &Path, project: &Project) -> Option<String> {
    if given.extension().is_some_and(|e| e.eq_ignore_ascii_case("pbip")) {
        return name_of(given);
    }
    [&project.report, &project.semantic_model]
        .into_iter()
        .flatten()
        .filter_map(|d| d.file_stem()?.to_str())
        .map(|stem| format!("{stem}.pbip"))
        .find(|n| project.root.join(n).is_file())
}

fn read_file(path: &Path, key: String, files: &mut Files, total: &mut u64) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", path.display());
    let len = std::fs::metadata(path).map_err(err)?.len();
    *total = total.saturating_add(len);
    if files.len() >= MAX_FILES || *total > MAX_BYTES {
        return Err(format!(
            "{}: the project holds more than {MAX_FILES} files or {MAX_BYTES} bytes",
            path.display()
        ));
    }
    files.insert(key, Arc::new(std::fs::read(path).map_err(err)?));
    Ok(())
}

/// The files below an item folder. `.pbi/` holds one machine's settings and data: left alone.
fn walk(dir: &Path, rel: &str, depth: usize, files: &mut Files, total: &mut u64) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", dir.display());
    if depth > MAX_DEPTH {
        return Err(format!("{}: folders nested too deeply", dir.display()));
    }
    for entry in std::fs::read_dir(dir).map_err(err)? {
        let entry = entry.map_err(err)?;
        let path = entry.path();
        let Some(name) = name_of(&path) else {
            return Err(format!("{}: the name is not valid Unicode", path.display()));
        };
        let key = format!("{rel}/{name}");
        let kind = entry.file_type().map_err(err)?;
        if kind.is_symlink() {
            return Err(format!(
                "{} is a link, which a merge does not follow",
                path.display()
            ));
        } else if kind.is_dir() {
            if !name.eq_ignore_ascii_case(".pbi") {
                walk(&path, &key, depth.saturating_add(1), files, total)?;
            }
        } else if !name.ends_with(TMP_SUFFIX) {
            read_file(&path, key, files, total)?;
        }
    }
    Ok(())
}

/// Merges the projects at `base`, `ours` and `theirs`, checks the result and, with `out`, writes
/// it: over ours when `out` is ours' folder, else as a new project of the same name.
pub(crate) fn merge(
    s: &Session,
    [base, ours, theirs]: [&str; 3],
    out: Option<&str>,
    on_conflict: OnConflict,
) -> Result<Outcome, String> {
    let ours = load(s, "ours", ours, None)?;
    let base = load(s, "base", base, Some(&ours.items))?;
    let theirs = load(s, "theirs", theirs, Some(&ours.items))?;
    for (what, v) in [("base", &base), ("theirs", &theirs)] {
        if v.model != ours.model && ![v.model, ours.model].contains(&ModelFormat::Missing) {
            return Err(format!(
                "ours keeps its model as {}, {what} as {}: convert one of them first (bicraft-cli convert)",
                ours.model.as_str().to_uppercase(),
                v.model.as_str().to_uppercase()
            ));
        }
        if v.report != ours.report && ![v.report, ours.report].contains(&ReportFormat::Missing) {
            return Err(format!(
                "ours and {what} keep their reports in two formats (PBIR and the legacy report.json): \
                 convert one of them first (bicraft-cli convert)"
            ));
        }
    }
    let target = out.map(|out| Target::find(s, out, &ours)).transpose()?;
    let items = Items {
        pbip: ours.items.pbip.clone().or_else(|| theirs.items.pbip.clone()),
        model: ours.items.model.clone().or_else(|| theirs.items.model.clone()),
        report: ours.items.report.clone().or_else(|| theirs.items.report.clone()),
    };
    let read = |files: &Files| read_content(files, &items);
    let followed = names_followed(&items, [&base, &ours, &theirs], read);
    let [base_files, ours_files, theirs_files] = match &followed {
        Some(f) => [&f.base, &f.ours, &f.theirs],
        None => [&base.files, &ours.files, &theirs.files],
    };
    let pages = items.report.as_ref().map(|d| format!("{d}/definition/pages/"));
    let moved = pages.and_then(|p| folders_followed(&p, [base_files, ours_files, theirs_files]));
    let [base_files, ours_files, theirs_files] = match &moved {
        Some(files) => files.each_ref(),
        None => [base_files, ours_files, theirs_files],
    };
    let merged = Merge::run(&items, base_files, ours_files, theirs_files);
    let way = |w: OnConflict| -> &Files {
        match w {
            OnConflict::Markers => &merged.marked,
            OnConflict::Ours => &merged.ours,
            OnConflict::Theirs => &merged.theirs,
        }
    };
    // markers do not read: what is checked is the merge without them
    let checked = way(if on_conflict == OnConflict::Theirs {
        OnConflict::Theirs
    } else {
        OnConflict::Ours
    });
    let mut problems = Vec::new();
    for (what, v) in [("base", &base), ("ours", &ours), ("theirs", &theirs)] {
        if let Some(said) = &v.interrupted {
            problems.push(json!({"severity": "warning", "object": what, "message": said}));
        }
    }
    let (mut unread, mut merged_content) = (None, None);
    match read(checked) {
        Ok(content) => {
            merged_content = Some(content.clone());
            // a side that did not read before the merge has nothing to compare with
            let side = |files: &Files| read(files).unwrap_or_default();
            problems.extend(introduced(
                &side(base_files),
                side(ours_files),
                side(theirs_files),
                content,
            ));
        }
        Err(e) => {
            problems.push(json!({"severity": "error", "object": "project",
                "message": format!("the merged project does not read: {e}")}));
            unread = Some(e);
        }
    }
    let result = way(on_conflict);
    let mut folded: HashMap<String, &str> = HashMap::new();
    for path in result.keys() {
        if let Some(other) = folded.insert(names::key(path), path) {
            problems.push(
                json!({"severity": "error", "object": "project", "message": format!(
                "`{other}` and `{path}` differ by letter case or the form of accents only: Windows and macOS keep one of them")}),
            );
        }
    }
    if let Some(target) = target {
        if let (true, Some(e)) = (target.in_place, unread) {
            return Err(format!(
                "the merged project does not read ({e}): nothing was written over ours; give a new folder to \
                 look at it"
            ));
        }
        target.write(result, &ours)?;
    }
    Ok(Outcome {
        conflicts: merged.conflicts,
        problems,
        changes: changes(&ours.files, result),
        followed: followed.map(|f| f.names).unwrap_or_default(),
        content: merged_content,
    })
}

/// The three versions with the names each side changed followed in the two others.
fn names_followed(
    items: &Items,
    versions: [&Version; 3],
    read: impl Fn(&Files) -> Result<Content, String>,
) -> Option<merge_names::Followed> {
    let contents = versions.map(|v| read(&v.files).ok());
    let [Some(b), Some(o), Some(t)] = &contents else {
        return None;
    };
    let [base, ours, theirs] = versions;
    let model = items.model.as_ref().map(|d| match ours.model {
        ModelFormat::Tmsl => format!("{d}/model.bim"),
        _ => format!("{d}/definition/"),
    });
    let report = items.report.as_ref().map(|d| format!("{d}/"));
    let at = Places {
        model: model.as_deref(),
        report: report.as_deref(),
    };
    let side = |content, v| {
        let v: &Version = v;
        Side {
            content,
            files: &v.files,
        }
    };
    let (base, ours, theirs) = (side(b, base), side(o, ours), side(t, theirs));
    merge_names::follow(&at, &base, &ours, &theirs)
}

/// Each folder of a list of pages or visuals, by the name its file says.
type Folders = BTreeMap<String, String>;

/// The folders directly in `at` that hold `file`, by the `name` in it, else their own. `None`: two have one name.
fn folders_in(files: &Files, at: &str, file: &str) -> Option<Folders> {
    let mut out = Folders::new();
    for (path, bytes) in files
        .range(at.to_string()..)
        .take_while(|(p, _)| p.starts_with(at))
    {
        let Some((folder, rest)) = path.get(at.len()..).and_then(|p| p.split_once('/')) else {
            continue;
        };
        if rest != file {
            continue;
        }
        let text = std::str::from_utf8(bytes).unwrap_or_default();
        let doc: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).unwrap_or_default();
        let name = doc.get("name").and_then(Value::as_str).unwrap_or(folder);
        if out.insert(name.to_string(), folder.to_string()).is_some() {
            return None;
        }
    }
    Some(out)
}

/// The folder each name has in the merge: the one a side gave it, ours' when both did. `None`: two would share one, or
/// both sides added one of a name.
fn folders_merged([base, ours, theirs]: [&Folders; 3]) -> Option<Folders> {
    let names: BTreeSet<&String> = base.keys().chain(ours.keys()).chain(theirs.keys()).collect();
    let mut taken = HashSet::new();
    let mut out = Folders::new();
    for name in names {
        let was = base.get(name);
        // (added on both sides: two objects, whatever their name)
        if was.is_none()
            && ours
                .get(name)
                .is_some_and(|o| theirs.get(name).is_some_and(|t| t != o))
        {
            return None;
        }
        let changed = [ours, theirs].map(|side| side.get(name).filter(|f| Some(*f) != was));
        let folder = changed.into_iter().flatten().next().or(was)?;
        if !taken.insert(names::key(folder)) {
            return None;
        }
        out.insert(name.clone(), folder.clone());
    }
    Some(out)
}

/// The three versions with each page and each visual in one folder, the new one where a side renamed it by hand:
/// the `name` in its file says which it is. `None`: none was renamed, or they cannot be told apart.
fn folders_followed(pages: &str, versions: [&Files; 3]) -> Option<[Files; 3]> {
    let read = |files: &Files| folders_in(files, pages, "page.json");
    let [b, o, t] = versions.map(read);
    let own = [b?, o?, t?];
    let merged = folders_merged(own.each_ref())?;
    // (the folder in a version, with its final `/`; the one it has in the merge)
    let mut moves: [BTreeMap<String, String>; 3] = Default::default();
    for (name, folder) in &merged {
        let to = format!("{pages}{folder}/");
        let at = own
            .each_ref()
            .map(|f| f.get(name).map(|f| format!("{pages}{f}/")));
        let mut visuals: [Folders; 3] = Default::default();
        for ((files, at), list) in versions.iter().zip(&at).zip(&mut visuals) {
            if let Some(at) = at {
                *list = folders_in(files, &format!("{at}visuals/"), "visual.json")?;
            }
        }
        let inside = folders_merged(visuals.each_ref())?;
        for ((moves, at), list) in moves.iter_mut().zip(&at).zip(&visuals) {
            let Some(at) = at else { continue };
            moves.insert(at.clone(), to.clone());
            for (visual, own) in list {
                let new = inside.get(visual)?;
                moves.insert(format!("{at}visuals/{own}/"), format!("{to}visuals/{new}/"));
            }
        }
    }
    if moves.iter().flatten().all(|(from, to)| from == to) {
        return None;
    }
    let moved = |files: &Files, moves: &BTreeMap<String, String>| -> Files {
        let new = |path: &String| {
            // the visual's folder, else its page's
            let ends = path.match_indices('/').rev().map(|(i, _)| i.saturating_add(1));
            let (rest, to) = ends
                .filter_map(|i| path.split_at_checked(i))
                .find_map(|(folder, rest)| Some((rest, moves.get(folder)?)))?;
            Some(format!("{to}{rest}"))
        };
        let all = files.iter();
        all.map(|(p, b)| (new(p).unwrap_or_else(|| p.clone()), b.clone()))
            .collect()
    };
    let [b, o, t] = versions;
    let [mb, mo, mt] = &moves;
    Some([moved(b, mb), moved(o, mo), moved(t, mt)])
}

/// What `result` changes in `ours`: `[{file, change: added|removed|changed}]`.
fn changes(ours: &Files, result: &Files) -> Vec<Value> {
    let names: BTreeSet<&String> = ours.keys().chain(result.keys()).collect();
    names
        .into_iter()
        .filter_map(|f| {
            let change = match (ours.get(f), result.get(f)) {
                (Some(a), Some(b)) if a == b => return None,
                (Some(_), Some(_)) => "changed",
                (Some(_), None) => "removed",
                _ => "added",
            };
            Some(json!({"file": f, "change": change}))
        })
        .collect()
}

/// The model and the report of a version's files.
fn read_content(files: &Files, items: &Items) -> Result<Content, String> {
    let utf8 = |path: &str, b: &Bytes| -> Result<String, String> {
        String::from_utf8(b.to_vec()).map_err(|_| format!("{path}: not UTF-8 text"))
    };
    let below = |item: &Option<String>, folder: &str| -> Vec<(String, Bytes)> {
        let Some(item) = item else {
            return Vec::new();
        };
        let prefix = format!("{item}/{folder}");
        files
            .range(prefix.clone()..)
            .take_while(|(p, _)| p.starts_with(&prefix))
            .filter_map(|(p, b)| Some((p.get(prefix.len()..)?.to_string(), b.clone())))
            .collect()
    };
    let one = |item: &Option<String>, name: &str| -> Option<&Bytes> {
        files.get(&format!("{}/{name}", item.as_deref()?))
    };
    let mut out = Content::default();
    if let Some(bim) = one(&items.model, "model.bim") {
        let text = utf8("model.bim", bim)?;
        out.model = Some(
            bicraft_tmsl::read(text.trim_start_matches('\u{feff}')).map_err(|e| format!("model.bim: {e}"))?,
        );
    } else {
        let docs = below(&items.model, "definition/")
            .into_iter()
            .filter(|(p, _)| p.to_ascii_lowercase().ends_with(".tmdl"))
            .map(|(p, b)| utf8(&p, &b).map(|t| (p, t)))
            .collect::<Result<Vec<_>, _>>()?;
        if !docs.is_empty() {
            out.model = Some(bicraft_tmdl::read_documents(&docs).map_err(|e| e.to_string())?);
        }
    }
    let docs = below(&items.report, "");
    if docs.iter().any(|(p, _)| p.starts_with("definition/")) {
        let docs: Vec<(String, Vec<u8>)> = docs.into_iter().map(|(p, b)| (p, b.to_vec())).collect();
        let report = bicraft_pbir::read_documents(&docs).map_err(|e| e.to_string())?;
        out.report = Some(crate::turn::from_file(report));
    } else if let Some(layout) = one(&items.report, "report.json") {
        let text = utf8("report.json", layout)?;
        let report = bicraft_layout::read_layout(text.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("report.json: {e}"))?;
        out.report = Some(crate::turn::from_file(report));
    }
    Ok(out)
}

// ---- the merge -------------------------------------------------------------------------------

/// One file of the project in the three versions, which may name it differently.
#[derive(Debug, Clone, Default)]
struct Unit {
    base: Option<String>,
    ours: Option<String>,
    theirs: Option<String>,
}

impl Unit {
    /// Its name in the result: the one a side changed, ours' when both did.
    fn path(&self) -> Option<&String> {
        match (&self.ours, &self.theirs) {
            (Some(o), Some(t)) if self.base.as_ref() == Some(o) => Some(t),
            (o, t) => o.as_ref().or(t.as_ref()),
        }
    }
}

/// What becomes of a page or a visual one side deleted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    /// The other side left it alone, or both deleted it.
    Gone,
    /// Ours changed it.
    OursChanged,
    /// Theirs did.
    TheirsChanged,
}

/// A page's or a visual's folder (with its final `/`) when one side deleted it.
type Fates = HashMap<String, Fate>;

#[derive(Default)]
struct Merge {
    conflicts: Vec<Value>,
    ours: Files,
    theirs: Files,
    marked: Files,
}

impl Merge {
    fn run(items: &Items, base: &Files, ours: &Files, theirs: &Files) -> Merge {
        let mut m = Merge::default();
        let definition = items.model.as_ref().map(|d| format!("{d}/definition/"));
        let pages = items.report.as_ref().map(|d| format!("{d}/definition/pages/"));
        let units = units(base, ours, theirs, definition.as_deref());
        // pages and visuals first: their folders are one object each
        let fates = pages
            .as_deref()
            .map(|p| m.fates(p, base, ours, theirs))
            .unwrap_or_default();
        // the objects a conflict keeps, by who changed them: their lists follow
        let mut stays: [HashSet<(String, String)>; 2] = Default::default();
        for (folder, fate) in &fates {
            let who = match fate {
                Fate::Gone => continue,
                Fate::OursChanged => 0,
                Fate::TheirsChanged => 1,
            };
            if let (Some(page), Some(s)) = (page_name(base, folder), stays.get_mut(who)) {
                s.insert(("pageOrder".to_string(), page));
            }
        }
        let index = |u: &Unit| {
            let is = |p: &Option<String>| {
                p.as_deref().is_some_and(|p| {
                    pages.as_deref().and_then(|d| p.strip_prefix(d)) == Some("pages.json")
                        || definition.as_deref().and_then(|d| p.strip_prefix(d)) == Some("model.tmdl")
                        || p.ends_with("/definition/bookmarks/bookmarks.json")
                })
            };
            is(&u.ours) || is(&u.theirs)
        };
        let (lists, others): (Vec<Unit>, Vec<Unit>) = units.into_iter().partition(index);
        for u in others {
            let fate = [&u.base, &u.ours, &u.theirs]
                .into_iter()
                .flatten()
                .find_map(|p| fate_of(&fates, pages.as_deref()?, p));
            if let Some((who, object)) = m.unit(&u, fate, base, ours, theirs)
                && let Some(s) = stays.get_mut(who)
            {
                s.insert(object);
            }
        }
        for u in lists {
            m.list(&u, &stays, base, ours, theirs);
        }
        if let Some(pages) = &pages {
            for files in [&mut m.ours, &mut m.theirs, &mut m.marked] {
                active_page(files, pages);
            }
        }
        if let Some(report) = items.report.as_ref().map(|d| format!("{d}/report.json")) {
            for files in [&mut m.ours, &mut m.theirs, &mut m.marked] {
                active_section(files, &report, [base, ours, theirs]);
            }
        }
        m
    }

    /// Puts one file in the three results. Two objects renamed to one file: the first stays, and
    /// that is said.
    fn put(&mut self, path: &str, ways: &Ways) {
        let mut clash = false;
        for (files, bytes) in [
            (&mut self.ours, &ways.ours),
            (&mut self.theirs, &ways.theirs),
            (&mut self.marked, &ways.marked),
        ] {
            if let Some(b) = bytes {
                if files.contains_key(path) {
                    clash = true;
                } else {
                    files.insert(path.to_string(), b.clone());
                }
            }
        }
        if clash {
            self.conflicts
                .push(json!({"file": path, "path": "", "property": "file",
                "ours": "written by one object", "theirs": "written by another"}));
        }
    }

    /// Merges one file; the object it declares when a conflict on its deletion keeps it, and who
    /// changed it.
    fn unit(
        &mut self,
        u: &Unit,
        fate: Option<Fate>,
        base: &Files,
        ours: &Files,
        theirs: &Files,
    ) -> Option<(usize, (String, String))> {
        let path = u.path()?.clone();
        let (b, o, t, emptied) = versions(u, &path, [base, ours, theirs]);
        // a page or a visual one side deleted, as a whole
        match fate {
            Some(Fate::Gone) => return None,
            Some(Fate::OursChanged) => {
                self.put(&path, &Ways::ours_only(o));
                return None;
            }
            Some(Fate::TheirsChanged) => {
                self.put(&path, &Ways::theirs_only(t));
                return None;
            }
            None => {}
        }
        match (b, o, t) {
            (b, Some(o), Some(t)) => {
                let ways = if o == t || b.as_ref() == Some(&t) {
                    Ways::same(o)
                } else if b.as_ref() == Some(&o) {
                    Ways::same(t)
                } else {
                    self.merge_file(&path, b.as_ref(), &o, &t, [None; 3])
                };
                self.put(&path, &ways.without_empty(&path, emptied));
            }
            (None, Some(x), None) | (None, None, Some(x)) => self.put(&path, &Ways::same(x)),
            (Some(b), Some(x), None) | (Some(b), None, Some(x)) => {
                if unchanged(&path, &b, &x) {
                    return None;
                }
                let by_ours = u.ours.is_some();
                let kept = kept_object(&path, &x);
                let object = kept.as_ref().map(|(_, shown)| shown.clone()).unwrap_or_default();
                self.gone_or_changed(&path, &object, by_ours);
                self.put(
                    &path,
                    &if by_ours {
                        Ways::ours_only(Some(x))
                    } else {
                        Ways::theirs_only(Some(x))
                    },
                );
                return kept.map(|(listed, _)| (usize::from(!by_ours), listed));
            }
            (_, None, None) => {}
        }
        None
    }

    /// A conflict on an object one side deleted and the other changed.
    fn gone_or_changed(&mut self, file: &str, object: &str, by_ours: bool) {
        let (ours, theirs) = if by_ours {
            ("changed", "deleted")
        } else {
            ("deleted", "changed")
        };
        self.conflicts.push(
            json!({"file": file, "path": object, "property": "object", "ours": ours, "theirs": theirs}),
        );
    }

    /// Merges a file both sides changed. `keep`: what stays in its lists with ours' side of the
    /// conflicts, with theirs', and with both.
    fn merge_file(
        &mut self,
        path: &str,
        b: Option<&Bytes>,
        o: &Bytes,
        t: &Bytes,
        keep: [Option<Keep<'_>>; 3],
    ) -> Ways {
        match merge_texts(path, b, o, t, keep) {
            Ok((ways, conflicts)) => {
                self.conflicts.extend(conflicts.into_iter().map(|mut c| {
                    if let Some(c) = c.as_object_mut() {
                        c.shift_insert(0, "file".to_string(), json!(path));
                    }
                    c
                }));
                ways
            }
            // an image, a file of another kind, a version that does not read: one value
            Err(why) => {
                let size = |b: &Bytes| json!(format!("<{} bytes>", b.len()));
                self.conflicts.push(
                    json!({"file": path, "path": "", "property": "file", "base": b.map(size),
                    "ours": size(o), "theirs": size(t), "note": why}),
                );
                Ways {
                    ours: Some(o.clone()),
                    theirs: Some(t.clone()),
                    marked: Some(o.clone()),
                }
            }
        }
    }

    /// Merges a file that lists objects of other files (`pages.json`, `model.tmdl`): what a
    /// conflict keeps stays listed.
    fn list(
        &mut self,
        u: &Unit,
        stays: &[HashSet<(String, String)>; 2],
        base: &Files,
        ours: &Files,
        theirs: &Files,
    ) {
        let [by_ours, by_theirs] = stays;
        let Some(path) = u.path() else {
            return;
        };
        let (b, o, t, emptied) = versions(u, path, [base, ours, theirs]);
        let (false, Some(o), Some(t)) = (by_ours.is_empty() && by_theirs.is_empty(), o, t) else {
            self.unit(u, None, base, ours, theirs);
            return;
        };
        let has = |s: &HashSet<(String, String)>, list: &str, name: &str| {
            // a bookmark is in the list, or in a group's
            let list = if list == "children" { "items" } else { list };
            s.contains(&(list.to_string(), name.to_string()))
        };
        let keep_ours = |list: &str, name: &str| has(by_ours, list, name);
        let keep_theirs = |list: &str, name: &str| has(by_theirs, list, name);
        let keep_both = |list: &str, name: &str| keep_ours(list, name) || keep_theirs(list, name);
        let keep: [Option<Keep<'_>>; 3] = [Some(&keep_ours), Some(&keep_theirs), Some(&keep_both)];
        let ways = self.merge_file(path, b.as_ref(), &o, &t, keep);
        self.put(path, &ways.without_empty(path, emptied));
    }

    /// The pages and visuals one side deleted. Changed by the other side in any of their files,
    /// they are conflicts.
    fn fates(&mut self, pages: &str, base: &Files, ours: &Files, theirs: &Files) -> Fates {
        let mut out = Fates::new();
        // each folder, the page's it is in, and the file it exists by
        let mut folders: Vec<(String, String, &str)> = Vec::new();
        for path in base.keys() {
            let parts: Vec<&str> = path
                .strip_prefix(pages)
                .map(|p| p.split('/').collect())
                .unwrap_or_default();
            match parts.as_slice() {
                [page, "page.json"] => {
                    let folder = format!("{pages}{page}/");
                    folders.push((folder.clone(), folder, "page.json"));
                }
                [page, "visuals", visual, "visual.json"] => {
                    let of = format!("{pages}{page}/");
                    folders.push((format!("{of}visuals/{visual}/"), of, "visual.json"));
                }
                _ => {}
            }
        }
        // a page comes before its visuals, which go or stay with it
        folders.sort();
        for (folder, page, anchor) in folders {
            if out.contains_key(&page) {
                continue;
            }
            let has = |f: &Files| f.contains_key(&format!("{folder}{anchor}"));
            let by_ours = match (has(ours), has(theirs)) {
                (true, true) => continue,
                (false, false) => {
                    out.insert(folder, Fate::Gone);
                    continue;
                }
                (o, _) => o,
            };
            let side = if by_ours { ours } else { theirs };
            let below = |f: &Files| -> BTreeMap<String, Bytes> {
                f.range(folder.clone()..)
                    .take_while(|(p, _)| p.starts_with(&folder))
                    .map(|(p, b)| (p.clone(), b.clone()))
                    .collect()
            };
            let (was, is) = (below(base), below(side));
            let same = was.keys().eq(is.keys())
                && was
                    .iter()
                    .zip(is.values())
                    .all(|((p, a), b)| a == b || unchanged(p, a, b));
            if same {
                out.insert(folder, Fate::Gone);
                continue;
            }
            let object = describe(base, pages, &folder);
            self.gone_or_changed(&format!("{folder}{anchor}"), &object, by_ours);
            let fate = if by_ours {
                Fate::OursChanged
            } else {
                Fate::TheirsChanged
            };
            out.insert(folder, fate);
        }
        out
    }
}

/// The three versions of a file. One that goes with the last object it lists (`relationships.tmdl`,
/// `bookmarks.json`) is an empty list on the side that has none left, not a deleted file; the last
/// answer is whether one was read so.
fn versions(
    u: &Unit,
    path: &str,
    [base, ours, theirs]: [&Files; 3],
) -> (Option<Bytes>, Option<Bytes>, Option<Bytes>, bool) {
    let of = |f: &Files, p: &Option<String>| p.as_ref().and_then(|p| f.get(p)).cloned();
    let (b, mut o, mut t) = (of(base, &u.base), of(ours, &u.ours), of(theirs, &u.theirs));
    if let Some(was) = &b
        && o.is_some() != t.is_some()
        && let Some(empty) = emptied(path, was)
    {
        o = o.or_else(|| Some(empty.clone()));
        t = t.or(Some(empty));
        return (b, o, t, true);
    }
    (b, o, t, false)
}

/// The array that holds what a JSON file lists, for a file that goes with its last object.
fn list_of(path: &str) -> Option<&'static str> {
    if path.ends_with("/definition/bookmarks/bookmarks.json") {
        Some("items")
    } else if path.ends_with("/definition/reportExtensions.json") {
        Some("entities")
    } else {
        None
    }
}

/// `was` with nothing left in its list; `None`: the file is an object of its own.
fn emptied(path: &str, was: &Bytes) -> Option<Bytes> {
    let text = if let Some(list) = list_of(path) {
        let mut doc: Value = serde_json::from_slice(was).ok()?;
        *doc.get_mut(list)? = json!([]);
        serde_json::to_string_pretty(&doc).ok()?
    } else {
        // the model's files outside `tables/`, `roles/`, `cultures/` and `perspectives/`
        let (_, name) = path.split_once("/definition/")?;
        if name.contains('/') || !name.ends_with(".tmdl") {
            return None;
        }
        String::new()
    };
    Some(Arc::new(text.into_bytes()))
}

impl Ways {
    /// Without the versions of a list file that list nothing, when a side had no such file
    /// (`emptied`).
    fn without_empty(mut self, path: &str, emptied: bool) -> Ways {
        if !emptied {
            return self;
        }
        for way in [&mut self.ours, &mut self.theirs, &mut self.marked] {
            let empty = way.as_ref().is_some_and(|b| match list_of(path) {
                Some(list) => serde_json::from_slice::<Value>(b)
                    .is_ok_and(|v| v.get(list).and_then(Value::as_array).is_some_and(Vec::is_empty)),
                None => path.ends_with(".tmdl") && b.iter().all(u8::is_ascii_whitespace),
            });
            if empty {
                *way = None;
            }
        }
        self
    }
}

/// The object a file holds, when a conflict on its deletion keeps it: how its list names it (the
/// list, or the object's kind, and its name), and how a conflict does.
fn kept_object(path: &str, bytes: &Bytes) -> Option<((String, String), String)> {
    let text = std::str::from_utf8(bytes).ok()?;
    if path.ends_with(".bookmark.json") {
        let doc: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        let name = doc.get("name")?.as_str()?;
        let shown = doc.get("displayName").and_then(Value::as_str).unwrap_or(name);
        return Some((
            ("items".to_string(), name.to_string()),
            format!("bookmark {}", Value::from(shown)),
        ));
    }
    if !path.to_ascii_lowercase().ends_with(".tmdl") {
        return None;
    }
    let d = bicraft_tmdl::declared(text).into_iter().next()?;
    let shown = format!("{} {}", d.kind, d.name);
    Some(((d.kind, d.name), shown))
}

/// What the page or visual folder `path` is in became, a page before its visuals.
fn fate_of(fates: &Fates, pages: &str, path: &str) -> Option<Fate> {
    let rest = path.strip_prefix(pages)?;
    let mut parts = rest.split('/');
    let page = format!("{pages}{}/", parts.next()?);
    if let Some(f) = fates.get(&page) {
        return Some(*f);
    }
    if parts.next()? != "visuals" {
        return None;
    }
    fates.get(&format!("{page}visuals/{}/", parts.next()?)).copied()
}

fn json_at(files: &Files, path: &str) -> Option<Value> {
    let text = std::str::from_utf8(files.get(path)?).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// The name `pageOrder` knows a page by, from its folder; `None` for a visual's folder.
fn page_name(files: &Files, folder: &str) -> Option<String> {
    let page = json_at(files, &format!("{folder}page.json"))?;
    let own = folder.trim_end_matches('/').rsplit('/').next();
    page.get("name")
        .and_then(Value::as_str)
        .or(own)
        .map(str::to_string)
}

/// `page "Overview" / visual v1`.
fn describe(files: &Files, pages: &str, folder: &str) -> String {
    let rest = folder.strip_prefix(pages).unwrap_or(folder);
    let mut parts = rest.split('/');
    let page = parts.next().unwrap_or_default();
    let shown = json_at(files, &format!("{pages}{page}/page.json"))
        .and_then(|p| p.get("displayName")?.as_str().map(str::to_string))
        .unwrap_or_else(|| page.to_string());
    let page = format!("page {}", Value::from(shown));
    match (parts.next(), parts.next()) {
        (Some("visuals"), Some(v)) => format!("{page} / visual {v}"),
        _ => page,
    }
}

/// The page a report opens on, when the merge left it out: the first one.
fn active_page(files: &mut Files, pages: &str) {
    let path = format!("{pages}pages.json");
    let Some(meta) = json_at(files, &path) else {
        return;
    };
    let names: HashSet<String> = files
        .keys()
        .filter_map(|p| p.strip_suffix("page.json"))
        .filter(|p| p.starts_with(pages))
        .filter_map(|folder| page_name(files, folder))
        .collect();
    let Some(active) = meta.get("activePageName").and_then(Value::as_str) else {
        return;
    };
    let first = meta
        .get("pageOrder")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|p| names.contains(*p));
    let (false, Some(first), Some(text)) = (
        names.contains(active),
        first,
        files.get(&path).and_then(|b| std::str::from_utf8(b).ok()),
    ) else {
        return;
    };
    // the value alone is written anew; every other byte stays
    let quoted = |s: &str| Value::from(s).to_string();
    let from = text
        .find("\"activePageName\"")
        .and_then(|k| Some((k, text.get(k..)?.find(&quoted(active))?)));
    if let Some((k, v)) = from {
        let at = k.saturating_add(v);
        let after = at.saturating_add(quoted(active).len());
        if let (Some(head), Some(tail)) = (text.get(..at), text.get(after..)) {
            let new = format!("{head}{}{tail}", quoted(first));
            files.insert(path, Arc::new(new.into_bytes()));
        }
    }
}

/// The pages of a legacy report in their order, its configuration, and the page it opens on.
fn legacy_pages(files: &Files, report: &str) -> Option<(Vec<String>, String, usize)> {
    let doc = json_at(files, report)?;
    let mut pages: Vec<(f64, String)> = doc
        .get("sections")?
        .as_array()?
        .iter()
        .map(|s| {
            let place = s.get("ordinal").and_then(Value::as_f64).unwrap_or(0.0);
            let name = s.get("name").and_then(Value::as_str).unwrap_or_default();
            (place, name.to_string())
        })
        .collect();
    pages.sort_by(|a, b| a.0.total_cmp(&b.0));
    let config = doc.get("config")?.as_str()?.to_string();
    let index = serde_json::from_str::<Value>(&config)
        .ok()?
        .get("activeSectionIndex")?
        .as_u64()?;
    let names = pages.into_iter().map(|(_, n)| n).collect();
    Some((names, config, usize::try_from(index).ok()?))
}

/// A legacy report names the page it opens on by its place, which the pages the other side added,
/// removed or moved change: the place of the same page in the merge.
fn active_section(files: &mut Files, report: &str, versions: [&Files; 3]) {
    let Some((pages, config, index)) = legacy_pages(files, report) else {
        return;
    };
    let [base, ours, theirs] = versions.map(|f| {
        let (pages, _, i) = legacy_pages(f, report)?;
        pages.get(i).cloned()
    });
    // ours', unless only theirs moved to another page
    let wanted = if ours == base {
        [theirs, ours]
    } else {
        [ours, theirs]
    };
    let place = wanted
        .iter()
        .flatten()
        .find_map(|name| pages.iter().position(|p| p == name))
        .unwrap_or(0);
    let Some(text) = files.get(report).and_then(|b| std::str::from_utf8(b).ok()) else {
        return;
    };
    let quoted = |s: &str| Value::from(s).to_string();
    let key = "\"activeSectionIndex\":";
    if place != index
        && let Some(at) = config.find(key).map(|i| i.saturating_add(key.len()))
        && let (Some(head), Some(tail)) = (config.get(..at), config.get(at..))
    {
        let rest = tail.trim_start().trim_start_matches(|c: char| c.is_ascii_digit());
        let new = format!("{head}{place}{rest}");
        let text = text.replacen(&quoted(&config), &quoted(&new), 1);
        files.insert(report.to_string(), Arc::new(text.into_bytes()));
    }
}

/// Whether two versions of a file say the same.
fn unchanged(path: &str, a: &Bytes, b: &Bytes) -> bool {
    if a == b {
        return true;
    }
    let (Ok(a), Ok(b)) = (std::str::from_utf8(a), std::str::from_utf8(b)) else {
        return false;
    };
    match crate::merge::merge_kind(path) {
        Some("tmdl") => bicraft_tmdl::same_document(a, b),
        Some(_) => bicraft_diff::merge::same_json(a, b),
        None => false,
    }
}

/// The files of the three versions put together: by path, and a table by its `lineageTag` where
/// its file has another name (TMDL names the file after the table).
fn units(base: &Files, ours: &Files, theirs: &Files, definition: Option<&str>) -> Vec<Unit> {
    let (to_ours, to_theirs) = match definition {
        Some(d) => (moved(base, ours, d), moved(base, theirs, d)),
        None => Default::default(),
    };
    let claimed = |m: &HashMap<String, String>| -> HashSet<String> { m.values().cloned().collect() };
    let (mut used_ours, mut used_theirs) = (claimed(&to_ours), claimed(&to_theirs));
    let mut out = Vec::new();
    for p in base.keys() {
        let find = |side: &Files, moved: &HashMap<String, String>, used: &mut HashSet<String>| {
            if let Some(q) = moved.get(p) {
                return Some(q.clone());
            }
            (side.contains_key(p) && used.insert(p.clone())).then(|| p.clone())
        };
        out.push(Unit {
            base: Some(p.clone()),
            ours: find(ours, &to_ours, &mut used_ours),
            theirs: find(theirs, &to_theirs, &mut used_theirs),
        });
    }
    for q in ours.keys().filter(|q| !used_ours.contains(*q)) {
        let both = theirs.contains_key(q) && used_theirs.insert(q.clone());
        out.push(Unit {
            base: None,
            ours: Some(q.clone()),
            theirs: both.then(|| q.clone()),
        });
    }
    for q in theirs.keys().filter(|q| !used_theirs.contains(*q)) {
        out.push(Unit {
            theirs: Some(q.clone()),
            ..Unit::default()
        });
    }
    out
}

/// The files below `definition` whose object is in another file of `side`: base's path to side's.
fn moved(base: &Files, side: &Files, definition: &str) -> HashMap<String, String> {
    // only a file that differs may declare something else than before
    let differing = |a: &Files, b: &Files| -> Vec<(String, bicraft_tmdl::Declared)> {
        a.range(definition.to_string()..)
            .take_while(|(p, _)| p.starts_with(definition))
            .filter(|(p, x)| p.to_ascii_lowercase().ends_with(".tmdl") && b.get(*p) != Some(*x))
            .filter_map(|(p, x)| Some((p, std::str::from_utf8(x).ok()?)))
            .flat_map(|(p, text)| bicraft_tmdl::declared(text).into_iter().map(|d| (p.clone(), d)))
            .collect()
    };
    let (from, to) = (differing(base, side), differing(side, base));
    let mut by_tag: HashMap<(&str, &str), &str> = HashMap::new();
    let mut by_name: HashMap<(&str, String), &str> = HashMap::new();
    for (p, d) in &from {
        if let Some(tag) = &d.lineage_tag {
            by_tag.insert((&d.kind, tag), p);
        }
        by_name.insert((&d.kind, d.name.to_lowercase()), p);
    }
    let mut out: HashMap<String, String> = HashMap::new();
    let mut found = |p: &str, q: &str| {
        let taken = out.contains_key(p) || out.values().any(|v| v == q);
        if p != q && !taken {
            out.insert(p.to_string(), q.to_string());
        }
    };
    for (q, d) in &to {
        if let Some(p) = d
            .lineage_tag
            .as_ref()
            .and_then(|tag| by_tag.get(&(d.kind.as_str(), tag.as_str())))
        {
            found(p, q);
        }
    }
    for (q, d) in &to {
        // the same object in a file moved by hand
        if let Some(p) = by_name.get(&(d.kind.as_str(), d.name.to_lowercase()))
            && !side.contains_key(*p)
        {
            found(p, q);
        }
    }
    out
}

// ---- writing ---------------------------------------------------------------------------------

/// Where the merge is written.
struct Target {
    root: PathBuf,
    /// Over ours: files the merge left out are removed.
    in_place: bool,
}

impl Target {
    /// Refuses, before anything is merged, a place the result may not go to.
    fn find(s: &Session, out: &str, ours: &Version) -> Result<Target, String> {
        if out.trim().is_empty() {
            return Err("`out` is empty: give the folder to write the project to, or leave it out".into());
        }
        let given = Path::new(out);
        let is_file = given.extension().is_some_and(|e| e.eq_ignore_ascii_case("pbip"));
        if is_file && name_of(given) != ours.items.pbip {
            return Err(format!(
                "{out}: the merged project keeps the name of ours ({})",
                ours.items.pbip.as_deref().unwrap_or("no .pbip file")
            ));
        }
        let root = match given.parent() {
            Some(p) if is_file && !p.as_os_str().is_empty() => p.to_path_buf(),
            _ if is_file => PathBuf::from("."),
            _ => given.to_path_buf(),
        };
        let real = |p: &Path| std::fs::canonicalize(p).ok();
        let in_place = real(&root).is_some() && real(&root) == real(&ours.root);
        let names = [&ours.items.pbip, &ours.items.model, &ours.items.report];
        if !in_place {
            for name in names.into_iter().flatten() {
                if root.join(name).exists() {
                    return Err(format!(
                        "{} already exists: give an empty folder, or ours' own to merge into it",
                        root.join(name).display()
                    ));
                }
            }
        }
        if let Some(server) = s.server_config() {
            for name in names.into_iter().flatten() {
                let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
                server.check_project_target(&root, stem)?;
            }
        }
        Ok(Target { root, in_place })
    }

    /// Writes the merge, all of it or nothing: over ours in one commit, as a save, unless ours
    /// changed since it was read; else as a new project.
    fn write(&self, files: &Files, ours: &Version) -> Result<(), String> {
        let at = |rel: &str| rel.split('/').fold(self.root.clone(), |p, part| p.join(part));
        for rel in files.keys() {
            if rel.split('/').any(|p| matches!(p, "" | "." | "..")) {
                return Err(format!("{rel}: not a path inside the project"));
            }
        }
        // ours' own file, under another case too where the disk does not tell them apart
        let ours_folded: HashSet<String> = ours.files.keys().map(|k| names::key(k)).collect();
        let free = || -> Result<(), String> {
            for rel in files.keys() {
                let path = at(rel);
                if path.exists() && !(self.in_place && ours_folded.contains(&names::key(rel))) {
                    return Err(format!(
                        "{} already exists and is not of the projects merged: nothing was written",
                        path.display()
                    ));
                }
            }
            Ok(())
        };
        free()?;
        if !self.in_place {
            let files = files.iter().map(|(rel, b)| (rel.as_str(), b.as_slice()));
            return bicraft_pbip::create_files(&self.root, files).map_err(|e| e.to_string());
        }
        let mut c = Changes::new();
        // what the merge changes in ours, as it was read
        let mut was: Vec<(PathBuf, &Bytes)> = Vec::new();
        for (rel, bytes) in files {
            let old = ours.files.get(rel);
            if old == Some(bytes) {
                continue;
            }
            was.extend(old.map(|old| (at(rel), old)));
            c.write(at(rel), bytes.to_vec());
        }
        let mut dirs: BTreeSet<&Path> = BTreeSet::new();
        for (rel, old) in ours.files.iter().filter(|(rel, _)| !files.contains_key(*rel)) {
            was.push((at(rel), old));
            c.remove(at(rel));
            dirs.extend(Path::new(rel).ancestors().skip(1).filter(|d| *d != Path::new("")));
        }
        // a page's folder goes with its last file: what is inside a folder sorts after it
        for d in dirs.into_iter().rev() {
            c.prune(self.root.join(d));
        }
        bicraft_pbip::replace_files(&self.root, c, &mut |_| {
            free()?;
            match was
                .iter()
                .find(|(p, old)| !std::fs::read(p).is_ok_and(|now| now == ***old))
            {
                Some((p, _)) => Err(format!(
                    "{} changed while the projects were merged: another program saved it. Nothing was \
                     written; merge again",
                    p.display()
                )),
                None => Ok(()),
            }
        })
        .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tempdir::TempDir;

    #[test]
    fn a_merge_that_cannot_be_written_whole_changes_nothing() {
        let dir = TempDir::new("merge-write");
        let put = |rel: &str, text: &str| {
            let p = dir.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        };
        let names = ["S.Report/a.json", "S.Report/b.json", "S.Report/c.json"];
        let mut ours = Version {
            root: dir.to_path_buf(),
            items: Items::default(),
            model: ModelFormat::Missing,
            report: ReportFormat::Pbir,
            files: Files::new(),
            interrupted: None,
        };
        for n in names {
            put(n, "old");
            ours.files.insert(n.to_string(), Arc::new(b"old".to_vec()));
        }
        let target = Target {
            root: dir.to_path_buf(),
            in_place: true,
        };
        // the merge removes a and b, and changes c
        let merged = Files::from([(names[2].to_string(), Arc::new(b"new".to_vec()))]);
        let text = |n: &str| std::fs::read_to_string(dir.join(n)).ok();
        // somebody saved a file since it was read
        put(names[1], "theirs");
        assert!(target.write(&merged, &ours).is_err());
        assert_eq!(
            names.map(text),
            ["old", "theirs", "old"].map(|t| Some(t.to_string()))
        );
        // or put something else in its place
        std::fs::remove_file(dir.join(names[1])).unwrap();
        std::fs::create_dir(dir.join(names[1])).unwrap();
        assert!(target.write(&merged, &ours).is_err());
        assert_eq!(
            [text(names[0]), text(names[2])],
            [Some("old".to_string()), Some("old".to_string())]
        );
        std::fs::remove_dir(dir.join(names[1])).unwrap();
        put(names[1], "old");
        target.write(&merged, &ours).unwrap();
        assert_eq!(names.map(text), [None, None, Some("new".to_string())]);
    }
}
