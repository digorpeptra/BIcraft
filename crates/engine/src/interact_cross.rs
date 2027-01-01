//! Cross-report drillthrough (`docs/dev/interface.md`, "Drillthrough to another report"). In the
//! Power BI service a visual of one report drills through to a page of another report of the
//! same workspace or app when the source report allows it ("Allow visuals in this report to use
//! drillthrough targets from other reports", the report setting `useCrossReportDrillthrough` of
//! the public PBIR report schema) and the target page is a drillthrough page whose binding says
//! `referenceScope: CrossReport` (the public page schema: "Scope is across reports - for
//! cross-report drillthrough"). Microsoft Learn (cross-report drillthrough, read 2026-12-01)
//! says the fields are matched by name, table and column.
//!
//! The service cannot be observed here, so this is BIcraft's reading, not a measured behaviour:
//! - The other reports are the ones opened before in the session (`file.open`) and the report
//!   files (`.pbix`, `.pbip`) of the open file's folder: a served workspace's folder stands for
//!   the service workspace. Only their report is read (a PBIX's data model is not).
//! - A field matches when its table and column (or measure) names are written the same.
//! - The drillthrough does not change the session: `view.interact {action: "drillthrough",
//!   report}` answers a handoff (`cross_report`: the target file, its page, the filters it gets)
//!   and the caller opens that file and applies it with `view.interact {action:
//!   "drillthrough_apply"}` there. Carried filters that name a table or column the target's model
//!   lacks are dropped. The target page's Back returns to the source report (`cross_back`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use bicraft_model::SemanticModel;
use bicraft_report::{Page, Report, Visual};
use serde_json::{Value, json};

use super::Pv;
use super::drill::{self, PageField};
use crate::Session;

/// Most other reports looked at (opened before, then the folder's, by name).
const MAX_REPORTS: usize = 64;
/// Most files remembered as opened in the session.
const MAX_OPENED: usize = 32;
/// Most filters a handoff carries in each list.
const MAX_CARRIED: usize = 256;

/// A cross-report target page of another report.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CrossPage {
    /// The report as the handoff names it (server mode: relative to the workspace root, with `/`).
    pub report: String,
    /// The report's file name, for menus.
    pub file: String,
    pub page: String,
    pub label: String,
    pub fields: Vec<PageField>,
}

/// What identifies a version of a report file: its modification time and length, and for a
/// project its report folder's modification time.
type Stamp = (Option<SystemTime>, u64, Option<SystemTime>);

/// The target pages read from one file, and the version they were read from.
type Read = (Stamp, Arc<Vec<CrossPage>>);

/// The cross-report target pages of the files read, by path, until the file changes.
#[derive(Debug, Default)]
pub(crate) struct Cache {
    files: Mutex<HashMap<PathBuf, Read>>,
}

/// Whether the report lets its visuals drill through to other reports.
pub(crate) fn allowed(r: &Report) -> bool {
    crate::report_settings::cross_report_drillthrough(r)
}

/// Remembers the file `file.open` just opened.
pub(crate) fn remember(s: &mut Session) {
    let Some(path) = s
        .source
        .as_ref()
        .map(|x| crate::commands::source_path(x).to_path_buf())
    else {
        return;
    };
    s.opened.retain(|p| *p != path);
    s.opened.push(path);
    if s.opened.len() > MAX_OPENED {
        s.opened.remove(0);
    }
}

/// The open file's path.
fn current(s: &Session) -> Option<&Path> {
    s.source.as_ref().map(crate::commands::source_path)
}

/// How a handoff names `path`: in server mode relative to the workspace root, with `/`; else the
/// path itself.
fn handoff(s: &Session, path: &Path) -> String {
    match s.server_config() {
        Some(c) => c.shown(path).replace('\\', "/"),
        None => path.display().to_string(),
    }
}

/// A report path given by a caller: in server mode resolved under the workspace root (an
/// absolute path is accepted only when it is under the root, as `Session::execute` resolved it).
fn resolve(s: &Session, raw: &str) -> Result<PathBuf, String> {
    let Some(c) = s.server_config() else {
        return Ok(PathBuf::from(raw));
    };
    let p = Path::new(raw);
    if p.is_absolute() {
        if c.contains(p) {
            return Ok(p.to_path_buf());
        }
        return Err(format!(
            "server mode: `report` must be a path relative to the workspace root; `{}` is refused",
            raw.escape_debug()
        ));
    }
    c.resolve(raw).map_err(|why| {
        format!(
            "server mode: `report` must be a path relative to the workspace root; `{}` is refused: {why}",
            raw.escape_debug()
        )
    })
}

/// Whether `path` names a report file BIcraft reads: a `.pbix` or a `.pbip`.
fn is_report_file(path: &Path) -> bool {
    path.is_file()
        && path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("pbix") || e.eq_ignore_ascii_case("pbip"))
}

/// The report of the file at `path` (its report only).
fn read_report(s: &Session, path: &Path) -> Result<Report, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("pbix") => {
            let package = bicraft_opc::Package::open_deferring(
                path,
                &crate::sandbox::package_limits(),
                &[bicraft_pbix::DATA_MODEL],
            )
            .map_err(|e| format!("{}: {e}", path.display()))?;
            crate::sandbox::check_package(&package)?;
            crate::turn::read_package(&package).map_err(|e| e.to_string())
        }
        _ if ext.as_deref() == Some("pbip") || path.is_dir() => {
            let reading = bicraft_pbip::locate_to_read(path).map_err(|e| e.to_string())?;
            let reading = reading.telling();
            let project = &reading.project;
            if let Some(c) = s.server_config() {
                c.check_project(project)?;
            }
            crate::turn::read_project(project).map_err(|e| e.to_string())
        }
        _ => Err(format!(
            "{}: a cross-report target is a .pbix, a .pbip or a project folder",
            path.display()
        )),
    }
}

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::metadata(path).ok();
    let modified = meta.as_ref().and_then(|m| m.modified().ok());
    let len = meta.as_ref().map_or(0, std::fs::Metadata::len);
    // a project's pages live in its report folder: its entries changing changes its time
    let folder = bicraft_pbip::locate(path)
        .ok()
        .and_then(|p| p.report)
        .and_then(|r| std::fs::metadata(r.join("definition").join("pages")).ok())
        .and_then(|m| m.modified().ok());
    (modified, len, folder)
}

/// The cross-report target pages of `report`, named `name` in handoffs.
fn target_pages(r: &Report, name: &str, path: &Path) -> Vec<CrossPage> {
    let file = path
        .file_name()
        .map_or_else(|| name.to_string(), |f| f.to_string_lossy().into_owned());
    r.pages
        .iter()
        .filter(|p| drill::page_kind(p) == Some("Drillthrough") && drill::cross_report(p))
        .map(|p| CrossPage {
            report: name.to_string(),
            file: file.clone(),
            page: p.name.clone(),
            label: p.display_name.clone(),
            fields: drill::page_fields(p),
        })
        .collect()
}

/// The cross-report target pages of the file at `path` (none when it cannot be read).
fn pages_of(s: &Session, path: &Path) -> Arc<Vec<CrossPage>> {
    let st = stamp(path);
    if let Ok(m) = s.cross.files.lock()
        && let Some((at, pages)) = m.get(path)
        && *at == st
    {
        return pages.clone();
    }
    let pages = Arc::new(
        read_report(s, path)
            .map(|r| target_pages(&r, &handoff(s, path), path))
            .unwrap_or_default(),
    );
    if let Ok(mut m) = s.cross.files.lock() {
        if m.len() >= MAX_REPORTS * 4 {
            m.clear();
        }
        m.insert(path.to_path_buf(), (st, pages.clone()));
    }
    pages
}

/// The other reports: the files opened before in the session, then the report files of the
/// open file's folder (by name), the open file left out.
fn candidates(s: &Session) -> Vec<PathBuf> {
    let Some(here) = current(s) else {
        return Vec::new();
    };
    let same =
        |p: &Path| p == here || matches!((p.canonicalize(), here.canonicalize()), (Ok(a), Ok(b)) if a == b);
    let mut out: Vec<PathBuf> = Vec::new();
    for p in s.opened.iter().rev() {
        if is_report_file(p) && !same(p) && !out.contains(p) {
            out.push(p.clone());
        }
    }
    let folder = if here.is_dir() { Some(here) } else { here.parent() };
    // (a file named without its folder is in the current one)
    let listed = folder.map(|d| {
        if d.as_os_str().is_empty() {
            Path::new(".")
        } else {
            d
        }
    });
    if let (Some(dir), Some(Ok(entries))) = (folder, listed.map(std::fs::read_dir)) {
        let mut files: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .take(10_000)
            .map(|e| dir.join(e.file_name()))
            .filter(|p| is_report_file(p) && !same(p))
            .collect();
        files.sort();
        for p in files {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    // in server mode only files under the workspace root (links resolved)
    if let Some(c) = s.server_config() {
        out.retain(|p| c.contains(p));
    }
    out.truncate(MAX_REPORTS);
    out
}

/// Every cross-report target page the open report's visuals may reach: none unless the report
/// allows it.
pub(crate) fn targets(s: &Session) -> Vec<CrossPage> {
    if !s.report.as_ref().is_some_and(allowed) {
        return Vec::new();
    }
    candidates(s)
        .iter()
        .flat_map(|p| pages_of(s, p).iter().cloned().collect::<Vec<_>>())
        .collect()
}

/// `view.interact {action: "drillthrough", report, target}`: the handoff that opens page
/// `target` of the report at `report` filtered on `point` of visual `visual` (`shown`: at its drill level) of
/// `page`, with `context` (the source visual's filters, given when the target keeps all filters).
/// The session is not changed.
pub(crate) fn handoff_for(
    s: &Session,
    page: &Page,
    visual: &str,
    shown: &Visual,
    point: &[Pv],
    p: &Value,
    context: impl FnOnce() -> Vec<Value>,
) -> Result<Value, String> {
    let raw = p
        .get("report")
        .and_then(Value::as_str)
        .ok_or("`report` must be the other report's path")?;
    let target = p.get("target");
    let report = crate::report::report_ref(s)?;
    if !allowed(report) {
        return Err(
            "the report does not allow cross-report drillthrough (report.settings {cross_report_drillthrough: true})"
                .into(),
        );
    }
    let path = resolve(s, raw)?;
    let other = read_report(s, &path)?;
    let which = target.ok_or("`target` is required (the page of the other report)")?;
    let name = which.as_str().ok_or("`target` must be a page name")?;
    let t = other
        .pages
        .iter()
        .find(|p| p.name == name)
        .or_else(|| other.pages.iter().find(|p| p.display_name == name))
        .ok_or_else(|| format!("the other report: {}", crate::not_found::page(&other, name)))?;
    if drill::page_kind(t) != Some("Drillthrough") || !drill::cross_report(t) {
        return Err(format!(
            "page `{}` of the other report is not a cross-report drillthrough page",
            t.display_name
        ));
    }
    let (values, carried) = drill::through_filters(&drill::page_fields(t), point, shown, true)
        .map_err(|_| {
            format!(
                "the point holds none of the drillthrough fields of page `{}` (cross-report fields match by table and column name)",
                t.display_name
            )
        })?;
    let context = if drill::keep_all(t) { context() } else { Vec::new() };
    let here = current(s).map(|p| handoff(s, p));
    Ok(json!({
        "report": handoff(s, &path),
        "page": t.name,
        "label": t.display_name,
        "values": values.iter().map(|(n, f)| json!({"name": n, "filter": f})).collect::<Vec<_>>(),
        "point": carried,
        "context": context.into_iter().take(MAX_CARRIED).collect::<Vec<_>>(),
        "source": {"report": here, "page": page.name, "visual": visual},
    }))
}

/// The filters of list `key` of `p` (objects only), at most [`MAX_CARRIED`].
fn filter_list(p: &Value, key: &str) -> Result<Vec<Value>, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) => {
            if a.len() > MAX_CARRIED {
                return Err(format!("`{key}` holds at most {MAX_CARRIED} filters"));
            }
            if a.iter().any(|f| !f.is_object()) {
                return Err(format!("`{key}` must be a list of filters (objects)"));
            }
            Ok(a.clone())
        }
        Some(_) => Err(format!("`{key}` must be a list of filters")),
    }
}

/// Whether every table and column filter `f` names is in `model` (names as written).
fn fits(model: Option<&SemanticModel>, f: &Value) -> bool {
    let Some(m) = model else { return true };
    let mut alias: HashMap<String, String> = HashMap::new();
    for e in f.get("From").and_then(Value::as_array).into_iter().flatten() {
        if let (Some(n), Some(t)) = (
            e.get("Name").and_then(Value::as_str),
            e.get("Entity").and_then(Value::as_str),
        ) {
            if !m.tables.iter().any(|x| x.name == t) {
                return false;
            }
            alias.insert(n.to_string(), t.to_string());
        }
    }
    fn walk(v: &Value, depth: usize, out: &mut Vec<(String, String, bool)>) {
        if depth > 64 || out.len() > 1000 {
            return;
        }
        match v {
            Value::Object(o) => {
                for (k, x) in o {
                    if matches!(k.as_str(), "Column" | "Measure")
                        && let (Some(src), Some(prop)) = (
                            x.pointer("/Expression/SourceRef/Source").and_then(Value::as_str),
                            x.get("Property").and_then(Value::as_str),
                        )
                    {
                        out.push((src.to_string(), prop.to_string(), k == "Measure"));
                    }
                    walk(x, depth + 1, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|x| walk(x, depth + 1, out)),
            _ => {}
        }
    }
    let mut refs = Vec::new();
    walk(f, 0, &mut refs);
    refs.iter().all(|(src, prop, measure)| {
        let Some(t) = alias
            .get(src)
            .and_then(|t| m.tables.iter().find(|x| x.name == *t))
        else {
            return false;
        };
        if *measure {
            t.measures.iter().any(|x| x.name == *prop)
        } else {
            t.columns.iter().any(|x| x.name == *prop)
        }
    })
}

/// `view.interact {action: "drillthrough_apply", target, values, point?, context?, source?}`:
/// what [`handoff_for`] answered, applied in the target report's session. Returns the
/// drillthrough state and how many carried filters were dropped.
pub(crate) fn apply(
    model: Option<&SemanticModel>,
    report: &Report,
    p: &Value,
) -> Result<(String, drill::Through, usize), String> {
    let which = p
        .get("target")
        .and_then(Value::as_str)
        .ok_or("`target` is required (the handoff's page)")?;
    let t = report
        .pages
        .iter()
        .find(|x| x.name == which)
        .or_else(|| report.pages.iter().find(|x| x.display_name == which))
        .ok_or_else(|| crate::not_found::page(report, which))?;
    if drill::page_kind(t) != Some("Drillthrough") || !drill::cross_report(t) {
        return Err(format!(
            "page `{}` is not a cross-report drillthrough page",
            t.display_name
        ));
    }
    let names: Vec<String> = drill::page_fields(t).into_iter().map(|f| f.name).collect();
    let mut dropped = 0usize;
    let mut values = Vec::new();
    for e in filter_list(p, "values")? {
        let (Some(n), Some(f)) = (e.get("name").and_then(Value::as_str), e.get("filter")) else {
            return Err("each of `values` is {name, filter} (the handoff's)".into());
        };
        if names.iter().any(|x| x == n) && f.is_object() && fits(model, f) {
            values.push((n.to_string(), f.clone()));
        } else {
            dropped += 1;
        }
    }
    let mut keep = |list: Vec<Value>| -> Vec<Value> {
        let before = list.len();
        let kept: Vec<Value> = list.into_iter().filter(|f| fits(model, f)).collect();
        dropped += before - kept.len();
        kept
    };
    let point = keep(filter_list(p, "point")?);
    let context = keep(filter_list(p, "context")?);
    if values.is_empty() && point.is_empty() {
        return Err(format!(
            "none of the carried values fits page `{}` (its fields, or this model's tables and columns)",
            t.display_name
        ));
    }
    let src = p.get("source");
    let s_text = |k: &str| {
        src.and_then(|x| x.get(k))
            .and_then(Value::as_str)
            .map(|x| x.chars().take(4096).collect::<String>())
    };
    let from = s_text("report").map(|r| (r, s_text("page").unwrap_or_default()));
    Ok((
        t.name.clone(),
        drill::Through {
            source: (
                s_text("page").unwrap_or_default(),
                s_text("visual").unwrap_or_default(),
            ),
            values,
            point,
            context,
            from,
        },
        dropped,
    ))
}
