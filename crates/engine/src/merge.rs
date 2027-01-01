//! `file.merge` (`docs/dev/diff.md`, "Merging branches"): a three-way merge by object of one file of a
//! PBIP project, as git's merge driver calls it (a `.tmdl` file, `model.bim`, or a JSON file of the
//! project), or of a whole project ([`crate::merge_project`]).
//! Role: merge tmdl tmsl report
//!
//! The format comes from the file's name (`path`, else `ours`'s): git hands its driver temporary
//! copies, so the CLI passes the real name. TMDL merges in `bicraft-tmdl` ([`bicraft_tmdl::merge`]),
//! JSON in `bicraft-diff` ([`bicraft_diff::merge::merge_json`]). A `model.bim` holds the whole
//! model, so its merge is checked as a project's is ([`crate::merge_check`]). Nothing is written
//! without `out` or `report`, so a reader may run it without them.

use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::Session;
use crate::export_data::write_file;
use crate::merge_check::{Content, has_error, introduced};
use crate::merge_names::{self, Files, Places, Side};
use crate::merge_package;
use crate::merge_project::{self, is_project};
use crate::params::{allow, opt_str, str_param};

/// Largest version read (each of the three).
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// PBIR files, by exact name (`*.bookmark.json` too).
const PBIR_FILES: &[&str] = &[
    "report.json",
    "pages.json",
    "page.json",
    "visual.json",
    "mobile.json",
    "bookmarks.json",
    "version.json",
    "reportextensions.json",
];

/// A file's bytes, shared by the results that hold it.
pub(crate) type Bytes = Arc<Vec<u8>>;

/// Whether an object one side deleted stays in a list: the list (or the object's kind) and its name.
pub(crate) type Keep<'r> = &'r dyn Fn(&str, &str) -> bool;

/// What the merged file holds where both sides changed one value (`on_conflict`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OnConflict {
    /// Both, between git's conflict markers.
    Markers,
    Ours,
    Theirs,
}

impl OnConflict {
    fn parse(p: &Value) -> Result<OnConflict, String> {
        match opt_str(p, "on_conflict")? {
            None | Some("markers") => Ok(OnConflict::Markers),
            Some("ours") => Ok(OnConflict::Ours),
            Some("theirs") => Ok(OnConflict::Theirs),
            Some(other) => Err(format!(
                "on_conflict must be markers, ours or theirs (got `{other}`)"
            )),
        }
    }
}

/// One merged file with ours' side of its conflicts, with theirs', and with both between markers;
/// `None`: the file is not there.
#[derive(Debug, Clone, Default)]
pub(crate) struct Ways {
    pub ours: Option<Bytes>,
    pub theirs: Option<Bytes>,
    pub marked: Option<Bytes>,
}

impl Ways {
    pub(crate) fn same(b: Bytes) -> Ways {
        Ways {
            ours: Some(b.clone()),
            theirs: Some(b.clone()),
            marked: Some(b),
        }
    }

    /// A file theirs deleted and ours changed. The version that is left stays beside the
    /// conflict, as git leaves it.
    pub(crate) fn ours_only(b: Option<Bytes>) -> Ways {
        Ways {
            ours: b.clone(),
            theirs: None,
            marked: b,
        }
    }

    /// A file ours deleted and theirs changed.
    pub(crate) fn theirs_only(b: Option<Bytes>) -> Ways {
        Ways {
            ours: None,
            theirs: b.clone(),
            marked: b,
        }
    }

    pub(crate) fn way(&self, on: OnConflict) -> Option<&Bytes> {
        match on {
            OnConflict::Markers => self.marked.as_ref(),
            OnConflict::Ours => self.ours.as_ref(),
            OnConflict::Theirs => self.theirs.as_ref(),
        }
    }
}

/// What a file merges as, from its name: `tmdl`, `tmsl`, `pbir`, or `json` for the other JSON files
/// of a project.
pub(crate) fn merge_kind(path: &str) -> Option<&'static str> {
    let name = Path::new(path).file_name()?.to_str()?.to_ascii_lowercase();
    if name.ends_with(".tmdl") {
        Some("tmdl")
    } else if name.ends_with(".bim") {
        Some("tmsl")
    } else if PBIR_FILES.contains(&name.as_str()) || name.ends_with(".bookmark.json") {
        Some("pbir")
    } else if [".json", ".pbir", ".pbism", ".pbip", ".platform"]
        .iter()
        .any(|e| name.ends_with(e))
    {
        Some("json")
    } else {
        None
    }
}

/// One text merged: with both versions of each conflict, with ours' and with theirs'.
struct Texts {
    marked: String,
    ours: String,
    theirs: String,
    conflicts: Vec<Value>,
}

fn merge_text(path: &str, [base, ours, theirs]: [&str; 3], keep: Option<Keep<'_>>) -> Result<Texts, String> {
    let kind = merge_kind(path).ok_or_else(|| {
        format!(
            "{path} is not merged by object: only .tmdl files, model.bim and a project's JSON files are (merge \
             it line by line instead)"
        )
    })?;
    if kind == "tmdl" {
        let rules = bicraft_tmdl::MergeRules {
            keep,
            json: Some(&bicraft_diff::merge::merge_json_text),
        };
        let m = bicraft_tmdl::merge_with(path, base, ours, theirs, &rules)
            .map_err(|e| format!("cannot merge by object: {e}"))?;
        let text = |v: &Option<String>| v.as_ref().map_or(Value::Null, |v| json!(v));
        return Ok(Texts {
            ours: m.ours().to_string(),
            theirs: m.theirs().to_string(),
            conflicts: m
                .conflicts
                .iter()
                .map(|c| {
                    json!({"path": c.path, "property": c.property, "base": text(&c.base),
                           "ours": text(&c.ours), "theirs": text(&c.theirs)})
                })
                .collect(),
            marked: m.text,
        });
    }
    let m = match keep {
        Some(keep) => bicraft_diff::merge::merge_json_keeping(base, ours, theirs, keep),
        None => bicraft_diff::merge::merge_json(base, ours, theirs),
    }
    .map_err(|e| format!("cannot merge {path} by object: {e}"))?;
    Ok(Texts {
        marked: m.marked().to_string(),
        theirs: m.theirs().to_string(),
        conflicts: m
            .conflicts
            .iter()
            .map(|c| {
                json!({"path": c.path, "property": c.property, "base": c.base, "ours": c.ours, "theirs": c.theirs})
            })
            .collect(),
        ours: m.text,
    })
}

/// Merges one file both sides changed. `keep`: what stays in its lists with ours' side of the
/// project's conflicts, with theirs', and with both.
pub(crate) fn merge_texts(
    path: &str,
    base: Option<&Bytes>,
    ours: &Bytes,
    theirs: &Bytes,
    keep: [Option<Keep<'_>>; 3],
) -> Result<(Ways, Vec<Value>), String> {
    fn utf8<'b>(what: &str, b: &'b Bytes) -> Result<&'b str, String> {
        std::str::from_utf8(b).map_err(|_| format!("{what} is not UTF-8 text"))
    }
    if [Some(ours), Some(theirs), base]
        .into_iter()
        .flatten()
        .any(|b| u64::try_from(b.len()).map_or(true, |n| n > MAX_BYTES))
    {
        return Err(format!("a version is larger than {MAX_BYTES} bytes"));
    }
    let texts = [
        base.map_or(Ok(""), |b| utf8("base", b))?,
        utf8("ours", ours)?,
        utf8("theirs", theirs)?,
    ];
    let bytes = |s: String| Some(Arc::new(s.into_bytes()));
    let [for_ours, for_theirs, for_both] = keep;
    let both = merge_text(path, texts, for_both)?;
    let (ours, theirs) = if for_ours.is_some() || for_theirs.is_some() {
        (
            merge_text(path, texts, for_ours)?.ours,
            merge_text(path, texts, for_theirs)?.theirs,
        )
    } else {
        (both.ours, both.theirs)
    };
    Ok((
        Ways {
            ours: bytes(ours),
            theirs: bytes(theirs),
            marked: bytes(both.marked),
        },
        both.conflicts,
    ))
}

fn read(what: &str, path: &str) -> Result<Bytes, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("{what} {path}: {e}"))?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{what} {path}: {e}"))?;
    if u64::try_from(bytes.len()).map_or(true, |n| n > MAX_BYTES) {
        return Err(format!("{what} {path} is larger than {MAX_BYTES} bytes"));
    }
    Ok(Arc::new(bytes))
}

/// A `model.bim` read.
fn model(b: &Bytes) -> Result<Content, String> {
    let text = std::str::from_utf8(b).map_err(|e| e.to_string())?;
    let model = bicraft_tmsl::read(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    Ok(Content {
        model: Some(model),
        report: None,
    })
}

/// Three versions of a `model.bim` with the names each side changed followed in the two others, and those names.
fn names_followed(versions: [&Bytes; 3]) -> Option<([Bytes; 3], Vec<Value>)> {
    const PLACE: &str = "model.bim";
    let contents = versions.map(|b| model(b).ok());
    let [Some(b), Some(o), Some(t)] = &contents else {
        return None;
    };
    let files = versions.map(|b| Files::from([(PLACE.to_string(), b.clone())]));
    let [fb, fo, ft] = &files;
    let side = |content, files| Side { content, files };
    let at = Places {
        model: Some(PLACE),
        report: None,
    };
    let f = merge_names::follow(&at, &side(b, fb), &side(o, fo), &side(t, ft))?;
    let one = |files: &Files| files.get(PLACE).cloned();
    Some(([one(&f.base)?, one(&f.ours)?, one(&f.theirs)?], f.names))
}

/// The problems a merged `model.bim` has that neither side had.
fn model_problems(base: &Bytes, ours: &Bytes, theirs: &Bytes, merged: Option<&Bytes>) -> Vec<Value> {
    let side = |b: &Bytes| model(b).unwrap_or_default();
    match merged.map(model) {
        Some(Ok(m)) => introduced(&side(base), side(ours), side(theirs), m),
        Some(Err(e)) => vec![json!({"severity": "error", "object": "model",
            "message": format!("the merged model does not read: {e}")})],
        None => Vec::new(),
    }
}

/// A path as an answer shows it: in server mode, relative to the workspace.
fn shown(s: &Session, path: &str) -> String {
    s.server_config()
        .map_or_else(|| path.to_string(), |c| c.shown(Path::new(path)))
}

/// `file.merge {base, ours, theirs, path?, out?, report?, on_conflict?}`.
pub(crate) fn file_merge(s: &Session, p: &Value) -> Result<Value, String> {
    run(s, p).map_err(|e| match s.server_config() {
        // where the workspace is on the server is nobody's business
        Some(c) => e.replace(
            &format!("{}{}", c.root().display(), std::path::MAIN_SEPARATOR),
            "",
        ),
        None => e,
    })
}

fn run(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["base", "ours", "theirs", "path", "out", "report", "on_conflict"],
    )?;
    let paths = [
        str_param(p, "base")?,
        str_param(p, "ours")?,
        str_param(p, "theirs")?,
    ];
    let [base_path, ours_path, theirs_path] = paths;
    let on = OnConflict::parse(p)?;
    let mut out = opt_str(p, "out")?;
    let name = opt_str(p, "path")?;
    let mut result = Map::new();
    let packages = paths.iter().any(|p| merge_package::extension(p).is_some());
    let projects = !packages && paths.iter().any(|p| is_project(p));
    let (kind, conflicts, problems, text) = if name.is_none() && projects {
        let m = merge_project::merge(s, paths, out, on)?;
        result.insert("changes".into(), Value::Array(m.changes));
        result.insert("followed".into(), Value::Array(m.followed));
        ("project", m.conflicts, Some(m.problems), None)
    } else if let Some(package) = [name.unwrap_or(ours_path)]
        .into_iter()
        .chain(paths)
        .find(|p| merge_package::extension(p).is_some())
    {
        if out.is_some_and(|o| o.trim().is_empty()) {
            return Err("`out` is empty: give the file to write, or leave it out".into());
        }
        let (m, written) = merge_package::merge(s, paths, package, out, on)?;
        if !written && let Some(asked) = out.take() {
            result.insert(
                "not_written".into(),
                json!(format!(
                    "{}: a package holds no conflict markers; settle each conflict with on_conflict ours or \
                         theirs, or write the merge as a project (a folder)",
                    shown(s, asked)
                )),
            );
        }
        result.insert("changes".into(), Value::Array(m.changes));
        result.insert("followed".into(), Value::Array(m.followed));
        ("package", m.conflicts, Some(m.problems), None)
    } else {
        let name = name.unwrap_or(ours_path);
        if out.is_some_and(|o| o.trim().is_empty()) {
            return Err("`out` is empty: give the file to write, or leave it out".into());
        }
        let (base, ours, theirs) = (
            read("base", base_path)?,
            read("ours", ours_path)?,
            read("theirs", theirs_path)?,
        );
        let kind = merge_kind(name).unwrap_or("json");
        let followed = match kind {
            "tmsl" => names_followed([&base, &ours, &theirs]),
            _ => None,
        };
        let (base, ours, theirs) = match followed {
            Some(([base, ours, theirs], names)) => {
                result.insert("followed".into(), Value::Array(names));
                (base, ours, theirs)
            }
            None => (base, ours, theirs),
        };
        let (ways, conflicts) = merge_texts(name, Some(&base), &ours, &theirs, [None; 3])?;
        let checked = ways.way(match on {
            OnConflict::Theirs => OnConflict::Theirs,
            _ => OnConflict::Ours,
        });
        let problems = (kind == "tmsl").then(|| model_problems(&base, &ours, &theirs, checked));
        (kind, conflicts, problems, ways.way(on).cloned())
    };
    let clean = conflicts.is_empty() && !problems.as_deref().is_some_and(has_error);
    let mut answer = Map::new();
    answer.insert("kind".into(), json!(kind));
    answer.insert("clean".into(), json!(clean));
    if let Some(report) = opt_str(p, "report")? {
        let doc = json!({
            "path": shown(s, name.unwrap_or(ours_path)),
            "base": shown(s, base_path),
            "ours": shown(s, ours_path),
            "theirs": shown(s, theirs_path),
            "kind": kind,
            "clean": clean,
            "conflicts": conflicts,
            "problems": problems.as_deref().unwrap_or_default(),
        });
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
        write_file(Path::new(report), &bytes)?;
        answer.insert("report".into(), json!(shown(s, report)));
    }
    answer.insert("conflicts".into(), Value::Array(conflicts));
    if let Some(problems) = problems {
        answer.insert("problems".into(), Value::Array(problems));
    }
    answer.append(&mut result);
    if let Some(out) = out {
        if let Some(text) = &text {
            write_file(Path::new(out), text)?;
        }
        answer.insert("out".into(), json!(shown(s, out)));
    } else if let Some(text) = &text {
        answer.insert("text".into(), json!(String::from_utf8_lossy(text)));
    }
    Ok(Value::Object(answer))
}
