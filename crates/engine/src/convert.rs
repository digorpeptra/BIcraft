//! Conversions between file kinds (gap G3, M3.3): `file.save_as` to a kind other than the open
//! file's, and `file.convert {from, to}` (the same in a private session).
//!
//! Every conversion goes through the session's model and report; no format crate talks to
//! another. What each target gets:
//!
//! | Target | Model | Report | Data |
//! |---|---|---|---|
//! | `.pbit` | TMSL `DataModelSchema` | as the source holds it (PBIR, or the legacy layout) | none |
//! | `.pbix` | the source's `DataModel` / `cache.abf`, metadata edits written in; else built from scratch | as the source holds it | the source's, else computed (`crate::pbix_new`) |
//! | `.pbip` | TMDL (default) or TMSL | PBIR, or `report.json` for a legacy source | `.pbi/cache.abf` from the source's data (`cache`, default on) |
//!
//! - A legacy report stays legacy unless `report_format: "pbir"` asks for the conversion (never
//!   silently). The conversion keeps bookmarks metadata and phone layouts as PBIR documents and
//!   drops the legacy-only properties, which are counted in the warnings.
//! - A PBIX needs table data: it comes from an open PBIX or from a PBIP whose
//!   `.pbi/cache.abf` holds the data (same XPress9 framing as a PBIX `DataModel`, see
//!   `docs/formats/pbip.md`). A new model, a `model.bim`, a PBIT or a project without a cache
//!   gets a `DataModel` built from scratch (`crate::pbix_new`): tables whose source bicraft
//!   cannot run are refused by name, or written without rows with `empty_tables: true`.
//! - The model diagram (`DiagramLayout` / `diagramLayout.json`) and the report's
//!   `StaticResources/` and `CustomVisuals/` files are carried over; parts with no counterpart in
//!   the target are listed in `warnings`.
//!
//! The written file is read back before the session switches to it, like every `file.save_as`.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use bicraft_env::aside::Growing;
use bicraft_model::SemanticModel;
use bicraft_pbip::ModelFormat;
use bicraft_report::{Report, Resource};
use serde_json::{Map, Value, json};

use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::write_memory::WriteMemory;
use crate::{Session, Source};

/// What `file.save_as` should do with a request.
pub(crate) enum Route {
    /// The conversion ran; this is the command's result.
    Done(Value),
    /// Not a conversion: `file.save_as`'s own path handles it, with these params (conversion-only
    /// keys removed).
    Default(Value),
}

/// The keys only conversions accept.
const CONVERSION_KEYS: [&str; 3] = ["report_format", "cache", "empty_tables"];

/// Where a conversion writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Pbix,
    Pbit,
    Pbip(ModelFormat),
    Bim,
}

impl Target {
    fn name(self) -> &'static str {
        match self {
            Target::Pbix => "pbix",
            Target::Pbit => "pbit",
            Target::Pbip(ModelFormat::Tmsl) => "pbip-tmsl",
            Target::Pbip(_) => "pbip-tmdl",
            Target::Bim => "bim",
        }
    }
}

/// What the session holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Pbix,
    Pbit,
    /// A package without a model (a thin report).
    Thin,
    Project,
    Bim,
    /// `model.new`, never saved.
    New,
}

impl Origin {
    fn of(s: &Session) -> Origin {
        match &s.source {
            None => Origin::New,
            Some(Source::Bim { .. }) => Origin::Bim,
            Some(Source::Project { .. }) => Origin::Project,
            Some(Source::Package { package, .. }) => match bicraft_pbix::inventory(package).kind {
                bicraft_pbix::Kind::Pbix => Origin::Pbix,
                bicraft_pbix::Kind::Pbit => Origin::Pbit,
                bicraft_pbix::Kind::Thin => Origin::Thin,
            },
        }
    }

    fn name(self) -> &'static str {
        match self {
            Origin::Pbix => "pbix",
            Origin::Pbit => "pbit",
            Origin::Thin => "package",
            Origin::Project => "pbip",
            Origin::Bim => "bim",
            Origin::New => "new",
        }
    }
}

/// `report_format`: keep the source's report form, or convert a legacy report to PBIR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReportMode {
    Keep,
    Pbir,
}

/// The target named by `format` (or, without it, by the extension); `None` when neither names
/// one (`file.save_as` then explains).
fn target_of(format: Option<&str>, ext: Option<&str>) -> Result<Option<Target>, String> {
    let from_ext = match ext {
        Some("pbix") => Some(Target::Pbix),
        Some("pbit") => Some(Target::Pbit),
        Some("bim") => Some(Target::Bim),
        None | Some("pbip") => Some(Target::Pbip(ModelFormat::Tmdl)),
        Some(_) => None,
    };
    let Some(f) = format else {
        return Ok(from_ext);
    };
    let named = match f.to_ascii_lowercase().as_str() {
        "pbix" => Target::Pbix,
        "pbit" => Target::Pbit,
        "pbip" | "pbip-tmdl" => Target::Pbip(ModelFormat::Tmdl),
        "pbip-tmsl" => Target::Pbip(ModelFormat::Tmsl),
        "bim" => Target::Bim,
        _ => return Ok(None),
    };
    // A package or model.bim target must carry its extension, so Desktop and file.open recognize
    // it; a project path must not name another kind of file.
    let clash = match named {
        Target::Pbix | Target::Pbit => from_ext != Some(named),
        Target::Pbip(_) => matches!(ext, Some("pbix" | "pbit" | "bim")),
        Target::Bim => matches!(ext, Some("pbix" | "pbit" | "pbip")),
    };
    if clash {
        return Err(format!(
            "format `{f}` does not match the path's extension (.{})",
            ext.unwrap_or_default()
        ));
    }
    Ok(Some(named))
}

/// Whether the open file's report is a legacy layout.
pub(crate) fn source_is_legacy(s: &Session) -> bool {
    match &s.source {
        Some(Source::Package { package, .. }) => {
            bicraft_pbix::inventory(package).report_format == bicraft_pbix::ReportFormat::Legacy
        }
        Some(Source::Project { project, .. }) => project.report_format == bicraft_pbip::ReportFormat::Legacy,
        _ => false,
    }
}

/// The `file.save_as` hook: runs the request when it is a conversion, else hands it back.
pub(crate) fn save_as(s: &mut Session, p: &Value) -> Result<Route, String> {
    let Some(path) = p.get("path").and_then(Value::as_str) else {
        return Ok(Route::Default(without_conversion_keys(p)));
    };
    let path = PathBuf::from(path);
    let ext = crate::save::extension(&path);
    let target = match target_of(opt_str(p, "format")?, ext.as_deref())? {
        Some(t) => t,
        None => return Ok(Route::Default(without_conversion_keys(p))),
    };
    let mode = match opt_str(p, "report_format")? {
        None => None,
        Some(f) if f.eq_ignore_ascii_case("keep") => Some(ReportMode::Keep),
        Some(f) if f.eq_ignore_ascii_case("pbir") => Some(ReportMode::Pbir),
        Some(f) => {
            return Err(format!(
                "unknown report_format `{f}` (expected keep or pbir; a PBIR report cannot be turned into a \
                 legacy layout)"
            ));
        }
    };
    let cache = opt_bool(p, "cache")?;
    let empty_tables = opt_bool(p, "empty_tables")?;
    let origin = Origin::of(s);
    let legacy = source_is_legacy(s);
    // (edits the older layout has no place for: another file may keep the report otherwise)
    let mode = mode.or_else(|| (!not_in_the_layout(s).is_empty()).then_some(ReportMode::Pbir));
    let handled = match (target, origin) {
        (Target::Bim, _)
        | (Target::Pbix | Target::Pbit, Origin::Thin)
        | (Target::Pbip(_), Origin::Bim | Origin::New) => false,
        (Target::Pbix, Origin::Pbix) | (Target::Pbit, Origin::Pbit) => {
            mode == Some(ReportMode::Pbir) && legacy
        }
        _ => true,
    };
    if !handled {
        if target == Target::Bim && (mode.is_some() || cache.is_some()) {
            return Err(
                "`report_format` and `cache` do not apply to a model.bim (it holds no report or data)".into(),
            );
        }
        if cache == Some(true) && matches!(origin, Origin::Bim | Origin::New) {
            return Err(format!(
                "`cache`: the open model ({}) has no table data to put in .pbi/cache.abf",
                origin.name()
            ));
        }
        if cache.is_some() && !matches!(target, Target::Pbip(_)) {
            return Err("`cache` applies to .pbip targets".into());
        }
        if empty_tables.is_some() {
            return Err("`empty_tables` applies to .pbix targets built without an existing DataModel".into());
        }
        let mut rest = without_conversion_keys(p);
        if let Some(o) = rest.as_object_mut()
            && matches!(target, Target::Pbix | Target::Pbit)
        {
            o.remove("format");
        }
        return Ok(Route::Default(rest));
    }
    allow(
        p,
        &[
            "path",
            "format",
            "overwrite",
            "strict",
            "report_format",
            "cache",
            "empty_tables",
        ],
    )?;
    if cache.is_some() && !matches!(target, Target::Pbip(_)) {
        return Err("`cache` applies to .pbip targets".into());
    }
    if empty_tables.is_some() && target != Target::Pbix {
        return Err("`empty_tables` applies to .pbix targets".into());
    }
    let plan = Plan {
        path,
        target,
        origin,
        mode: mode.unwrap_or(ReportMode::Keep),
        cache,
        empty_tables: empty_tables.unwrap_or(false),
        overwrite: opt_bool(p, "overwrite")?.unwrap_or(false),
        strict: opt_bool(p, "strict")?.unwrap_or(false),
    };
    convert(s, &plan).map(Route::Done)
}

/// `p` without the keys only conversions know (`file.save_as`'s own path rejects them).
fn without_conversion_keys(p: &Value) -> Value {
    let mut rest = p.clone();
    if let Some(o) = rest.as_object_mut() {
        for k in CONVERSION_KEYS {
            o.remove(k);
        }
    }
    rest
}

/// `file.convert {from, to, ...}`: opens `from` in a private session and saves it as `to`. The
/// open file and its unsaved edits are left alone.
pub(crate) fn file_convert(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "from",
            "to",
            "format",
            "report_format",
            "cache",
            "empty_tables",
            "overwrite",
            "strict",
            "data_root",
        ],
    )?;
    let from = str_param(p, "from")?;
    let to = str_param(p, "to")?;
    // same mode: in server mode the private session resolves `from`, `to` and `data_root` itself
    let mut private = s.private();
    let mut open = Map::new();
    open.insert("path".into(), json!(from));
    if let Some(root) = p.get("data_root").filter(|v| !v.is_null()) {
        open.insert("data_root".into(), root.clone());
    }
    let opened = private
        .execute("file.open", &Value::Object(open))
        .map_err(|e| crate::refusal::not_opened("", from, &e))?;
    let mut params = Map::new();
    params.insert("path".into(), json!(to));
    for key in [
        "format",
        "report_format",
        "cache",
        "empty_tables",
        "overwrite",
        "strict",
    ] {
        if let Some(v) = p.get(key).filter(|v| !v.is_null()) {
            params.insert(key.into(), v.clone());
        }
    }
    let mut out = private.execute("file.save_as", &Value::Object(params))?;
    if let Some(o) = out.as_object_mut() {
        o.insert("from".into(), json!(from));
        if let Some(warnings) = o.get_mut("warnings").and_then(Value::as_array_mut) {
            warnings.extend(crate::disk::interrupted_in(&opened).map(|w| json!(w)));
        }
    }
    Ok(out)
}

/// The formats a view's Convert takes ([`convert_on`]).
pub(crate) const VIEW_CONVERT_FORMATS: [&str; 4] = ["pbix", "pbit", "pbip-tmdl", "pbip-tmsl"];

/// A viewer's Convert (`{action: "convert", format}`, [`Session::export_view`]): the saved file
/// of `s` converted to `format` (`pbix`, `pbit`, `pbip-tmdl` or `pbip-tmsl`) by `file.save_as`
/// in a private session that writes under the temporary folder; the file is read back (a project
/// as a ZIP of its folder) and the folder removed, so nothing is written in the workspace. The
/// answer says the format and the conversion's warnings, without any path.
pub(crate) fn convert_on(s: &Session, p: &Value) -> Result<crate::export_data::ViewExport, String> {
    allow(p, &["format"])?;
    let from = match &s.source {
        Some(Source::Package { path, .. } | Source::Project { path, .. } | Source::Bim { path }) => {
            path.clone()
        }
        None => return Err("the file is not saved yet: save it, then convert it".into()),
    };
    let format = opt_str(p, "format")?.unwrap_or("pbix");
    let ext = match format {
        "pbix" | "pbit" => format,
        "pbip-tmdl" | "pbip-tmsl" => "pbip",
        _ => {
            return Err(format!(
                "`format` must be one of {}",
                VIEW_CONVERT_FORMATS.join(", ")
            ));
        }
    };
    let stem = from
        .file_stem()
        .and_then(|x| x.to_str())
        .filter(|n| bicraft_pbip::validate_project_name(n).is_ok())
        .unwrap_or("report")
        .to_string();
    let dir = scratch_dir()?;
    let shown = dir.display().to_string();
    let hide = |e: String| e.replace(&shown, "(a temporary folder)");
    let run = || -> Result<crate::export_data::ViewExport, String> {
        let to = dir.join(format!("{stem}.{ext}"));
        let mut private = Session::default();
        private
            .execute("file.open", &json!({"path": from.display().to_string()}))
            .map_err(|e| format!("cannot open the saved file: {e}"))?;
        let done = private.execute(
            "file.save_as",
            &json!({"path": to.display().to_string(), "format": format}),
        )?;
        // a download holds the newest rows in its cache.abf, not the file of BIcraft's refresh beside it (G644)
        if let Some(Source::Project { project, .. }) = &private.source
            && let Some(rows) = crate::refresh::readable_snapshot_path(project)
        {
            std::fs::remove_file(&rows).map_err(|e| e.to_string())?;
        }
        let (name, bytes) = if ext == "pbip" {
            (format!("{stem}.zip"), zip_folder(&dir)?)
        } else {
            (format!("{stem}.{ext}"), read_capped(&to, "converted")?)
        };
        let mut result = json!({"format": format, "bytes": bytes.len()});
        if let Some(w) = done.get("warnings").and_then(Value::as_array) {
            let w: Vec<Value> = w
                .iter()
                .map(|x| json!(hide(x.as_str().map_or_else(|| x.to_string(), str::to_string))))
                .collect();
            result["warnings"] = json!(w);
        }
        Ok(crate::export_data::ViewExport { result, name, bytes })
    };
    run().map_err(hide)
}

/// The bytes of the file `to` a view's export wrote under the temporary folder, at most
/// [`crate::MAX_EXPORT_RETURN_BYTES`] (`what` names it in errors: `converted`, `redacted`).
pub(crate) fn read_capped(to: &Path, what: &str) -> Result<Vec<u8>, String> {
    let len = std::fs::metadata(to)
        .map_err(|e| format!("cannot read the {what} file: {e}"))?
        .len();
    if usize::try_from(len).map_or(true, |n| n > crate::MAX_EXPORT_RETURN_BYTES) {
        return Err(format!(
            "the {what} file is {len} bytes, more than a download carries ({})",
            crate::MAX_EXPORT_RETURN_BYTES
        ));
    }
    std::fs::read(to).map_err(|e| format!("cannot read the {what} file: {e}"))
}

/// A new empty folder of its own under the temporary folder, removed with its guard
/// ([`convert_on`], `crate::redact::redact_on`).
pub(crate) fn scratch_dir() -> Result<bicraft_env::scratch::Scratch, String> {
    bicraft_env::scratch::Scratch::new("view-convert")
        .map_err(|e| format!("cannot create a temporary folder: {e}"))
}

/// The files under `dir` as a ZIP archive, by `/`-separated relative names in order; at most
/// [`crate::MAX_EXPORT_RETURN_BYTES`] of files, 16 folders deep.
pub(crate) fn zip_folder(dir: &Path) -> Result<Vec<u8>, String> {
    fn walk(root: &Path, at: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
        if depth > 16 {
            return Err("the converted project is nested too deep".into());
        }
        let entries = std::fs::read_dir(at).map_err(|e| format!("cannot read the converted project: {e}"))?;
        for e in entries.flatten() {
            let p = e.path();
            let kind = e
                .file_type()
                .map_err(|e| format!("cannot read the converted project: {e}"))?;
            if kind.is_dir() {
                walk(root, &p, depth.saturating_add(1), out)?;
            } else if kind.is_file() {
                let rel = p
                    .strip_prefix(root)
                    .map_err(|_| "a converted file is outside its folder")?;
                let name: Vec<&str> = rel.iter().filter_map(|c| c.to_str()).collect();
                out.push((name.join("/"), p));
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(dir, dir, 0, &mut files)?;
    files.sort();
    let mut pkg = bicraft_opc::Package::default();
    let mut total = 0usize;
    for (name, path) in files {
        let bytes = std::fs::read(&path).map_err(|e| format!("cannot read the converted project: {e}"))?;
        total = total.saturating_add(bytes.len());
        if total > crate::MAX_EXPORT_RETURN_BYTES {
            return Err(format!(
                "the converted project is more than a download carries ({} bytes)",
                crate::MAX_EXPORT_RETURN_BYTES
            ));
        }
        pkg.put(&name, bytes, false);
    }
    pkg.to_bytes()
        .map_err(|e| format!("cannot zip the converted project: {e}"))
}

struct Plan {
    path: PathBuf,
    target: Target,
    origin: Origin,
    mode: ReportMode,
    cache: Option<bool>,
    /// `.pbix` built from scratch: tables whose source cannot run are written without rows.
    empty_tables: bool,
    overwrite: bool,
    strict: bool,
}

/// The report as the target gets it.
enum ReportOut {
    Pbir {
        report: Box<Report>,
        /// A legacy report converted on request.
        converted: bool,
    },
    Legacy {
        layout: String,
        resources: Vec<(String, Vec<u8>)>,
    },
}

/// What the session switches to once the target is written.
struct Written {
    source: Source,
    model: SemanticModel,
    report: Result<Report, String>,
}

/// `model` with the data source version its Power Query partitions need, when it has some and says none
/// (or the default, `powerBI_V1`, which a file does not hold either): Power BI Desktop 2.161.851.0 opened
/// such a PBIX with its values, and every one of these tables went at its first refresh (2026-12-29).
pub(crate) fn with_source_version(model: &SemanticModel) -> Option<SemanticModel> {
    const KEY: &str = "defaultPowerBIDataSourceVersion";
    let said = model.extra.get(KEY).and_then(Value::as_str);
    let mut partitions = model.tables.iter().flat_map(|t| &t.partitions);
    let needed = said.is_none_or(|v| v.is_empty() || v.eq_ignore_ascii_case("powerBI_V1"))
        && partitions.any(|p| p.source_type.eq_ignore_ascii_case("m"));
    needed.then(|| {
        let mut m = model.clone();
        m.extra.insert(KEY.into(), json!("powerBI_V3"));
        m
    })
}

/// Says what [`with_source_version`] added.
pub(crate) const VERSION_ADDED: &str = "`defaultPowerBIDataSourceVersion: powerBI_V3` was added to the model: without it, \
    Power BI Desktop drops the tables that Power Query loads at the first refresh";

fn convert(s: &mut Session, plan: &Plan) -> Result<Value, String> {
    let mut warnings = Vec::new();
    let model = crate::commands::model(s)?;
    let versioned = with_source_version(model);
    if versioned.is_some() {
        warnings.push(VERSION_ADDED.into());
    }
    let model = versioned.as_ref().unwrap_or(model);
    let export = model;
    let report = report_out(s, plan.mode, &mut warnings)?;
    let diagram = diagram_layout(s, &mut warnings);
    // the editor settings in a project's form (a PBIX's `Settings` turned into it), for a project
    let editor = match (plan.target, s.editor_settings.as_deref()) {
        (Target::Pbip(_), Some(text)) => match crate::editor_settings::for_project(text) {
            Ok(t) => Some(t),
            Err(e) => {
                warnings.push(format!("the editor settings were not carried over: {e}"));
                None
            }
        },
        _ => None,
    };
    let copilot = crate::copilot::source_files(s, &mut warnings);
    let mut cache_written = false;
    let mut built_from_scratch = None;
    let mut long_paths = None;
    let written = match plan.target {
        Target::Pbit | Target::Pbix => {
            check_file_target(&plan.path, plan.overwrite)?;
            let extras = bicraft_pbixwriter::Extras {
                diagram_layout: diagram.as_deref(),
                copilot: &copilot,
            };
            let docs;
            let parts = match &report {
                ReportOut::Pbir { report, .. } => {
                    docs = bicraft_pbir::write_documents(report);
                    bicraft_pbixwriter::ReportParts::Pbir(&docs)
                }
                ReportOut::Legacy { layout, resources } => {
                    bicraft_pbixwriter::ReportParts::Legacy { layout, resources }
                }
            };
            let mut package = if plan.target == Target::Pbit {
                warnings.push(
                    "a PBIT holds the model without its data: Power BI Desktop loads the data when the \
                     template is opened"
                        .into(),
                );
                bicraft_pbixwriter::write_pbit_with(export, parts, &extras)
            } else {
                let bytes = match stored_data(s, model, true, &mut warnings)? {
                    Some(data) => {
                        if plan.empty_tables {
                            return Err(
                                "`empty_tables` applies to a .pbix built without an existing DataModel; \
                                 this one keeps the source's data"
                                    .into(),
                            );
                        }
                        warnings.extend(data.left);
                        data.bytes
                    }
                    None => {
                        let kept = kept_rows(s, model, true, &mut warnings);
                        let shaped = kept.as_ref().map(|k| k.shaped(model));
                        let (bytes, emptied) = crate::server_limits::stoppable(|| {
                            crate::pbix_new::data_model(
                                shaped.as_ref().unwrap_or(model),
                                s.data_root.as_deref(),
                                kept.clone(),
                                Some((&s.read_rows, &s.privacy)),
                                s.writing.clone(),
                                plan.empty_tables,
                            )
                        })
                        .map_err(|e| from_scratch_error(plan.origin, &e))?;
                        warnings.extend(kept.iter().flat_map(|k| k.said()));
                        if !emptied.is_empty() {
                            warnings.push(format!(
                                "written without rows (bicraft cannot run their source; Power BI Desktop \
                                 loads them on refresh): {}",
                                emptied.join(", ")
                            ));
                        }
                        built_from_scratch = Some(emptied);
                        bytes
                    }
                };
                bicraft_pbixwriter::write_pbix(bytes, parts, &extras)
            }
            .map_err(|e| e.to_string())?;
            if let Some(Source::Package { package: src, .. }) = &s.source {
                dropped_parts(src, &mut warnings);
            }
            if let Some(text) = &s.editor_settings
                && let Err(e) = crate::editor_settings::carry_into(text, &mut package)
            {
                warnings.push(format!("the editor settings were not carried over: {e}"));
            }
            write_package(&plan.path, package)?
        }
        Target::Pbip(format) => {
            let (dir, name) = project_target(&plan.path)?;
            if let Some(server) = s.server_config() {
                server.check_project_target(&dir, &name)?;
            }
            let data = match plan.cache {
                Some(false) => None,
                // the newest rows, as the project shows them: Desktop reads no other file
                _ => match stored_data(s, model, true, &mut warnings).or_else(|e| {
                    let older = stored_data(s, model, false, &mut Vec::new()).map_err(|_| e.clone())?;
                    if older.is_some() {
                        warnings.push(format!(
                            "the new .pbi/cache.abf has the rows of the project's own, not those of the last \
                             refresh, which Power BI Desktop will not show: {e}"
                        ));
                    }
                    Ok(older)
                }) {
                    Ok(d) => d,
                    Err::<_, String>(e) if plan.cache.is_none() => {
                        warnings.push(format!("no .pbi/cache.abf was written: {e}"));
                        None
                    }
                    Err(e) => return Err(e),
                },
            };
            warnings.extend(data.iter().flat_map(|d| d.left.iter().cloned()));
            if plan.cache == Some(true) && data.is_none() {
                return Err(format!(
                    "`cache`: the open {} has no table data to put in .pbi/cache.abf",
                    plan.origin.name()
                ));
            }
            if data.is_none() {
                warnings.push(
                    "the project has no .pbi/cache.abf: Power BI Desktop opens it without data until it is \
                     refreshed"
                        .into(),
                );
            }
            let mut files =
                project_file_list(&name, export, format, &report, data.is_some(), diagram.is_some());
            files.extend(copilot.iter().map(|(p, _)| format!("{name}.SemanticModel/{p}")));
            let long = crate::paths::long_paths(&dir, files.iter().map(String::as_str));
            if let Some((message, details)) = crate::paths::describe(&long) {
                if plan.strict {
                    return Err(format!("{message} (nothing was written)"));
                }
                warnings.push(message);
                long_paths = Some(details);
            }
            if let Some(Source::Package { package: src, .. }) = &s.source {
                dropped_parts(src, &mut warnings);
            }
            if data.is_some() {
                let target = dir
                    .join(format!("{name}.SemanticModel"))
                    .join(".pbi")
                    .join("cache.abf");
                crate::cache_abf::refuse_overwrite(s, &target)?;
            }
            cache_written = data.is_some();
            write_project(
                &dir,
                &name,
                export,
                format,
                &report,
                &ProjectExtras {
                    cache: data.as_ref().map(|d| &d.bytes),
                    diagram: diagram.as_deref(),
                    editor: editor.as_deref(),
                    copilot: &copilot,
                },
            )?
        }
        Target::Bim => return Err("internal error: a model.bim is not a conversion".into()),
    };
    let mut written = written;
    if plan.target == Target::Pbip(ModelFormat::Tmdl) {
        warnings.extend(tmdl_form(&mut written.model));
    }
    let (report_format, converted) = match &report {
        ReportOut::Pbir { converted, .. } => ("pbir", *converted),
        ReportOut::Legacy { .. } => ("legacy", false),
    };
    let saved = crate::commands::source_path(&written.source)
        .display()
        .to_string();
    let measures: usize = written.model.tables.iter().map(|t| t.measures.len()).sum();
    let mut out = json!({
        "saved": saved,
        "format": plan.target.name(),
        "converted_from": plan.origin.name(),
        "report_saved": true,
        "report_format": report_format,
        "report_converted_to_pbir": converted,
        "model": {"tables": written.model.tables.len(), "measures": measures, "relationships": written.model.relationships.len()},
        "warnings": warnings,
    });
    if let Some(o) = out.as_object_mut() {
        match plan.target {
            Target::Pbix => {
                o.insert("data".into(), json!(true));
                if let Some(emptied) = &built_from_scratch {
                    o.insert("built_from_scratch".into(), json!(true));
                    o.insert("empty_tables".into(), json!(emptied));
                }
            }
            Target::Pbip(_) => {
                o.insert("cache".into(), json!(cache_written));
            }
            _ => {}
        }
        if let Ok(r) = &written.report {
            o.insert(
                "report".into(),
                json!({"pages": r.pages.len(), "visuals": r.pages.iter().map(|p| p.visuals.len()).sum::<usize>()}),
            );
        }
        if let Some(details) = long_paths {
            o.insert("long_paths".into(), details);
        }
    }
    s.source = Some(written.source);
    match plan.target {
        // (what a new file is written with is no setting of the session's: G839)
        Target::Pbix | Target::Pbit => {
            s.editor_settings =
                crate::editor_settings::at_open(s).filter(|t| !bicraft_pbixwriter::is_default_text(t));
        }
        _ if editor.is_some() => s.editor_settings = editor,
        _ => {}
    }
    s.model = Some(written.model);
    s.model_error = None;
    s.dirty = false;
    match written.report {
        Ok(r) => {
            s.report = Some(r);
            s.report_error = None;
        }
        Err(e) => {
            s.report = None;
            s.report_error = Some(e);
        }
    }
    s.report_dirty = false;
    if plan.target == Target::Pbix {
        s.refresh = Default::default();
        if let Some(read) = crate::refresh_info::load(s)
            && let Some(o) = out.as_object_mut()
        {
            o.insert("read_at".into(), read.read_at());
        }
    }
    Ok(out)
}

/// Takes out of `model` what TMDL has no syntax for (`docs/formats/tmdl.md`, "TMSL only"), as the
/// written files lack it, with the warning naming it, if there is any.
pub(crate) fn tmdl_form(model: &mut SemanticModel) -> Option<String> {
    let mut ids = 0usize;
    for r in &mut model.roles {
        let members = r.extra.get_mut("members").and_then(Value::as_array_mut);
        for m in members.into_iter().flatten().filter_map(Value::as_object_mut) {
            if m.shift_remove("memberId").is_some() {
                ids = ids.saturating_add(1);
            }
        }
    }
    let mut sets = 0usize;
    for t in &mut model.tables {
        if let Some(Value::Array(list)) = t.extra.shift_remove("sets") {
            sets = sets.saturating_add(list.len());
        }
    }
    let mut left = Vec::new();
    if ids > 0 {
        left.push(format!("the memberId of {ids} role member(s)"));
    }
    if sets > 0 {
        left.push(format!("{sets} set(s)"));
    }
    (!left.is_empty()).then(|| {
        format!(
            "TMDL has no place for {}: not written (save as pbip-tmsl to keep it)",
            left.join(" and ")
        )
    })
}

/// The error of a `DataModel` built from scratch, with where the model came from.
fn from_scratch_error(origin: Origin, e: &str) -> String {
    let what = match origin {
        Origin::Pbit => "the PBIT holds no table data, so the PBIX data is computed by bicraft",
        Origin::Project => "the project has no .pbi/cache.abf, so the PBIX data is computed by bicraft",
        _ => "the model has no table data yet, so the PBIX data is computed by bicraft",
    };
    // (writing the tables without rows is no answer to a table that is too large)
    if e.contains("memory limit") {
        return format!("{what}, and {e}");
    }
    // a database or a web source: its rows are written once a refresh has read them
    let first = if e.contains(EXTERNAL) { REFRESH_FIRST } else { "" };
    format!(
        "{first}{what}, and {e}. Pass `empty_tables: true` to write tables whose source bicraft cannot run \
         without rows (Power BI Desktop loads them on refresh), or save as .pbit or .pbip instead"
    )
}

/// The report the target gets, from the session's report and the source's files.
fn report_out(s: &Session, mode: ReportMode, warnings: &mut Vec<String>) -> Result<ReportOut, String> {
    let raw = source_resources(s)?;
    if source_is_legacy(s) && mode == ReportMode::Keep {
        let original = legacy_text(s)?;
        let layout = match (&s.report, s.report_dirty) {
            (Some(r), true) => bicraft_layout::write_layout(&original, r).map_err(|e| {
                format!(
                    "the report edits cannot be written into the legacy layout: {e}; pass report_format: \
                     \"pbir\" to convert the report to PBIR"
                )
            })?,
            _ => original,
        };
        return Ok(ReportOut::Legacy {
            layout,
            resources: raw,
        });
    }
    let Some(report) = &s.report else {
        if let Some(e) = &s.report_error {
            return Err(format!(
                "the report of the open file cannot be read ({e}); nothing was converted, so it is not lost"
            ));
        }
        // No report (model.bim, model.new): a blank one-page report.
        let page = bicraft_pbip::ProjectIds::random().page_name;
        return Ok(ReportOut::Pbir {
            report: Box::new(bicraft_pbip::blank_report(&page)),
            converted: false,
        });
    };
    let mut report = report.clone();
    let converted = source_is_legacy(s);
    // what Desktop does of a legacy report (its groups flattened, …) is not for a PBIR one
    let converted = converted || has_legacy_keys(&report);
    if converted {
        let before = report.clone();
        let dropped = legacy_to_pbir(&mut report);
        warnings.extend(pbir_warnings(&before, &report, &dropped));
    }
    add_missing_resources(&mut report, raw);
    let report = crate::turn::for_file(&report, s.model.as_ref()).into_owned();
    Ok(ReportOut::Pbir {
        report: Box::new(report),
        converted,
    })
}

/// The original legacy layout text of the open file.
fn legacy_text(s: &Session) -> Result<String, String> {
    match &s.source {
        Some(Source::Package { package, .. }) => {
            let part = package
                .get(bicraft_pbix::LEGACY_LAYOUT)
                .ok_or("the package has no Report/Layout")?;
            bicraft_opc::decode_text(&part.name, &part.data)
                .map(|(t, _)| t)
                .map_err(|e| format!("Report/Layout: {e}"))
        }
        Some(Source::Project { project, .. }) => bicraft_pbip::read_legacy_layout(project)
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "the project has no report.json".to_string()),
        _ => Err("the open file has no legacy report".into()),
    }
}

/// The edits of a report that its file's older layout cannot hold, as last looked at.
#[derive(Debug, Default)]
pub(crate) struct LegacyLeft {
    /// The report looked at ([`crate::history::report_state`]).
    state: Option<u64>,
    edits: Vec<String>,
}

/// The report's edits not saved yet that the older layout of its file has no place for.
fn not_in_the_layout(s: &Session) -> Vec<String> {
    let Some(report) = s
        .report
        .as_ref()
        .filter(|_| s.report_dirty && source_is_legacy(s))
    else {
        return Vec::new();
    };
    match legacy_text(s).map(|text| bicraft_layout::write_layout(&text, report)) {
        Ok(Err(bicraft_layout::Error::Unwritable(edits))) => edits,
        _ => Vec::new(),
    }
}

/// After command `id`: what it did to a report that the older layout of its file cannot hold, `{edits, message}`. The
/// next save would refuse it, long after the edit; a save with the report in PBIR takes it.
pub(crate) fn left_by_the_layout(s: &mut Session, id: &str) -> Option<Value> {
    if ["file.", "project."].iter().any(|p| id.starts_with(p)) {
        s.legacy = LegacyLeft::default();
        return None;
    }
    let state = crate::history::report_state(s)?;
    if s.legacy.state == Some(state) {
        return None;
    }
    let edits = not_in_the_layout(s);
    let before = std::mem::replace(
        &mut s.legacy,
        LegacyLeft {
            state: Some(state),
            edits: edits.clone(),
        },
    );
    let new: Vec<String> = edits.into_iter().filter(|e| !before.edits.contains(e)).collect();
    (!new.is_empty()).then(|| {
        json!({
            "message": format!(
                "this file keeps its report in the older layout, which has no place for this edit ({}): file.save will \
                 refuse it. Undo it, or save the file under another name (file.save_as), which converts its report to PBIR",
                new.join("; ")
            ),
            "edits": new,
        })
    })
}

/// The source's raw report files (`StaticResources/…`, `CustomVisuals/…`), relative to the report
/// root, under the names the report gives them.
fn source_resources(s: &Session) -> Result<Vec<(String, Vec<u8>)>, String> {
    match &s.source {
        Some(Source::Package { package, .. }) => Ok(package
            .parts
            .iter()
            .filter_map(|p| {
                let rel = p.name.strip_prefix(bicraft_pbix::REPORT_PREFIX)?;
                let resource = rel.starts_with("StaticResources/") || rel.starts_with("CustomVisuals/");
                resource.then(|| (bicraft_pbix::report_path(rel), p.data.clone()))
            })
            .collect()),
        Some(Source::Project { project, .. }) => {
            bicraft_pbip::read_report_files(project).map_err(|e| e.to_string())
        }
        _ => Ok(Vec::new()),
    }
}

/// Adds the raw files the report does not hold yet (a PBIR package's `CustomVisuals/`, a legacy
/// project's resources).
fn add_missing_resources(report: &mut Report, raw: Vec<(String, Vec<u8>)>) {
    let mut known: std::collections::HashSet<String> =
        report.resources.iter().map(|r| r.path.to_lowercase()).collect();
    for (path, bytes) in raw {
        if known.insert(path.to_lowercase()) {
            report.resources.push(Resource { path, bytes });
        }
    }
}

/// `visualContainerMobileState` version for phone layouts converted from a legacy layout.
const MOBILE_SCHEMA: bicraft_versions::Schema = bicraft_versions::VISUAL_MOBILE_STATE;
const BOOKMARKS_SCHEMA: bicraft_versions::Schema = bicraft_versions::BOOKMARKS_METADATA;
const EXTENSIONS_SCHEMA: bicraft_versions::Schema = bicraft_versions::REPORT_EXTENSION;

/// Most dropped legacy properties named in a warning; the count is always exact.
const MAX_DROPPED_LISTED: usize = 20;

/// The report in the form the PBIR writer may write: a report read from a legacy layout carries
/// legacy-only keys (`legacy:…`) in its `extra` maps, which are translated (bookmarks metadata →
/// `bookmarks/bookmarks.json`, phone layouts → `visuals/<v>/mobile.json`) or dropped, never written
/// raw. Returns the report (borrowed when it has no such key) and what was dropped, as
/// `<object>: <legacy property>` lines.
pub(crate) fn pbir_form(report: &Report) -> (std::borrow::Cow<'_, Report>, Vec<String>) {
    if !has_legacy_keys(report) {
        return (std::borrow::Cow::Borrowed(report), Vec::new());
    }
    let mut owned = report.clone();
    let dropped = legacy_to_pbir(&mut owned);
    (std::borrow::Cow::Owned(owned), dropped)
}

/// What a report's PBIR form (`after`, [`pbir_form`]) does not keep of it, said.
pub(crate) fn pbir_warnings(before: &Report, after: &Report, dropped: &[String]) -> Vec<String> {
    let groups = |r: &Report| {
        let visuals = r.pages.iter().flat_map(|p| &p.visuals);
        visuals.filter(|v| v.extra.contains_key("visualGroup")).count()
    };
    let mut warnings: Vec<String> = dropped_warning(dropped).into_iter().collect();
    let gone = groups(before).saturating_sub(groups(after));
    if gone > 0 {
        warnings.push(format!(
            "{gone} visual group(s) of the legacy report were undone, their visuals left in place, as Power BI \
             Desktop does when it converts one without the modern visual header"
        ));
    }
    warnings
}

/// The warning listing what [`pbir_form`] dropped, if anything.
fn dropped_warning(dropped: &[String]) -> Option<String> {
    if dropped.is_empty() {
        return None;
    }
    let listed: Vec<&str> = dropped
        .iter()
        .take(MAX_DROPPED_LISTED)
        .map(String::as_str)
        .collect();
    let more = dropped.len().saturating_sub(listed.len());
    let tail = if more > 0 {
        format!("; and {more} more")
    } else {
        String::new()
    };
    Some(format!(
        "the report was written as PBIR: {} legacy-only properties have no PBIR form and were dropped (cached query data, internal ids, …): {}{tail}",
        dropped.len(),
        listed.join("; ")
    ))
}

fn has_legacy_keys(report: &Report) -> bool {
    let any = |m: &bicraft_report::Properties| m.keys().any(|k| k.starts_with(bicraft_layout::LEGACY_PREFIX));
    any(&report.extra)
        || any(&report.pages_extra)
        || any(&report.version_extra)
        || report
            .pages
            .iter()
            .any(|p| any(&p.extra) || p.visuals.iter().any(|v| any(&v.extra) || any(&v.visual_extra)))
}

/// Turns a report read from a legacy layout into a pure PBIR one: the bookmarks metadata and the
/// phone layouts become their PBIR documents (unless the report already holds them), every other
/// legacy-only key is removed. Returns what was dropped.
fn legacy_to_pbir(report: &mut Report) -> Vec<String> {
    let with_schema = |value: Value, schema: bicraft_versions::Schema| -> Option<Vec<u8>> {
        let Value::Object(map) = value else {
            return None;
        };
        let mut doc = Map::new();
        if !map.contains_key("$schema") {
            doc.insert("$schema".into(), json!(schema.url()));
        }
        doc.extend(map);
        serde_json::to_vec_pretty(&Value::Object(doc)).ok()
    };
    let mut docs = Vec::new();
    let mut dropped = Vec::new();
    if let Some(meta) = report.extra.shift_remove(bicraft_layout::BOOKMARKS_METADATA_KEY) {
        match with_schema(meta, BOOKMARKS_SCHEMA) {
            Some(bytes) => docs.push(("definition/bookmarks/bookmarks.json".to_string(), bytes)),
            None => dropped.push(format!("report: {}", bicraft_layout::BOOKMARKS_METADATA_KEY)),
        }
    }
    for page in &mut report.pages {
        for visual in &mut page.visuals {
            if let Some(mut state) = visual.extra.shift_remove(bicraft_layout::MOBILE_STATE_KEY) {
                // Desktop takes the phone formatting of PBIR `mobile.json` from the mobile state
                // document, not from the layout's `mobileObjects` / `mobileVcObjects`: only the
                // phone position is converted (docs/formats/legacy-layout-bb.md, visuals table).
                if let Value::Object(m) = &mut state {
                    for key in ["objects", "visualContainerObjects"] {
                        if m.shift_remove(key).is_some() {
                            dropped.push(format!(
                                "visual {}/{}: phone {key} (mobileObjects in the layout)",
                                page.name, visual.name
                            ));
                        }
                    }
                }
                match with_schema(state, MOBILE_SCHEMA) {
                    Some(bytes) => docs.push((
                        format!(
                            "definition/pages/{}/visuals/{}/mobile.json",
                            page.name, visual.name
                        ),
                        bytes,
                    )),
                    None => dropped.push(format!(
                        "visual {}/{}: {}",
                        page.name,
                        visual.name,
                        bicraft_layout::MOBILE_STATE_KEY
                    )),
                }
            }
        }
    }
    // Report-level measures: legacy `config.modelExtensions` → `reportExtensions.json`.
    let extensions = report
        .extra
        .get_mut(bicraft_layout::UNMAPPED_KEY)
        .and_then(Value::as_object_mut)
        .and_then(|u| u.shift_remove("config.modelExtensions"));
    if let Some(ext) = extensions {
        match bicraft_layout::report_extensions(&ext).and_then(|doc| with_schema(doc, EXTENSIONS_SCHEMA)) {
            Some(bytes) => docs.push(("definition/reportExtensions.json".to_string(), bytes)),
            None => dropped.push("report: config.modelExtensions".into()),
        }
    }
    list_legacy(&report.extra, "report", &mut dropped);
    list_legacy(&report.pages_extra, "pages", &mut dropped);
    list_legacy(&report.version_extra, "version", &mut dropped);
    for page in &report.pages {
        list_legacy(&page.extra, &format!("page {}", page.name), &mut dropped);
        for visual in &page.visuals {
            let at = format!("visual {}/{}", page.name, visual.name);
            list_legacy(&visual.extra, &at, &mut dropped);
            list_legacy(&visual.visual_extra, &at, &mut dropped);
        }
    }
    bicraft_layout::strip_legacy(report);
    let mut known: std::collections::HashSet<String> =
        report.resources.iter().map(|r| r.path.to_lowercase()).collect();
    for (path, bytes) in docs {
        if known.insert(path.to_lowercase()) {
            report.resources.push(Resource { path, bytes });
        }
    }
    dropped
}

/// Names the legacy-only properties of one `extra` map: each entry of a `legacy:unmapped` map
/// (keyed by its legacy path) and every other `legacy:` key.
fn list_legacy(map: &bicraft_report::Properties, at: &str, out: &mut Vec<String>) {
    for (k, v) in map
        .iter()
        .filter(|(k, _)| k.starts_with(bicraft_layout::LEGACY_PREFIX))
    {
        match v {
            Value::Object(inner) if k == bicraft_layout::UNMAPPED_KEY => {
                out.extend(inner.keys().map(|legacy| format!("{at}: {legacy}")));
            }
            _ => out.push(format!("{at}: {k}")),
        }
    }
}

/// The source's model diagram, when it has a usable one.
fn diagram_layout(s: &Session, warnings: &mut Vec<String>) -> Option<String> {
    // the diagram as edited in the session (`diagram.move`), else the file's
    if let Some(t) = &s.diagram_layout {
        return Some(t.clone());
    }
    let text = match &s.source {
        Some(Source::Package { package, .. }) => {
            let part = package.get("DiagramLayout")?;
            bicraft_opc::decode_text(&part.name, &part.data).ok()?.0
        }
        Some(Source::Project { project, .. }) => match bicraft_pbip::read_diagram_layout(project) {
            Ok(t) => t?,
            Err(e) => {
                warnings.push(format!("the model diagram was not carried over: {e}"));
                return None;
            }
        },
        _ => return None,
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(_)) => Some(text),
        _ => {
            warnings.push("the model diagram was not carried over: it is not a JSON object".into());
            None
        }
    }
}

/// The table data of the open file, in the `DataModel` framing, with the session's metadata
/// edits written in.
pub(crate) struct Data {
    pub bytes: bicraft_opc::FileBytes,
    /// What the edits make stale and could not be computed again, one sentence each.
    pub left: Vec<String>,
}

/// The rows the open project keeps ([`crate::kept_rows::Kept::of`]). A file of them that cannot be read
/// is said and left aside, as the evaluator leaves it.
fn kept_rows(
    s: &Session,
    model: &SemanticModel,
    newest: bool,
    warnings: &mut Vec<String>,
) -> Option<std::sync::Arc<crate::kept_rows::Kept>> {
    crate::kept_rows::Kept::of(s, model, newest).unwrap_or_else(|_| {
        // (its path is not for a reader who downloads the file)
        warnings.push(
            "the rows of the last refresh (.pbi/bicraft-data.bin) cannot be read and were not used".into(),
        );
        None
    })
}

/// [`source_data`], stopped when the command is.
fn stored_data(
    s: &Session,
    model: &SemanticModel,
    newest: bool,
    warnings: &mut Vec<String>,
) -> Result<Option<Data>, String> {
    crate::server_limits::stoppable(|| source_data(s, model, newest, warnings))
}

/// `newest`: the rows a project keeps from a refresh newer than its `cache.abf` replace the cache's
/// (G638); else they stand only for what the cache does not hold.
pub(crate) fn source_data(
    s: &Session,
    model: &SemanticModel,
    newest: bool,
    warnings: &mut Vec<String>,
) -> Result<Option<Data>, String> {
    match &s.source {
        Some(Source::Package { package, .. }) => {
            let Some(part) = package.get(bicraft_pbix::DATA_MODEL) else {
                return Ok(None);
            };
            if part.len() > bicraft_opc::MAX_PART_BYTES {
                return Err(format!(
                    "the {}-byte DataModel is too large to convert (it is only copied by file.save /\
                     file.save_as of the same format)",
                    part.len()
                ));
            }
            if !s.dirty {
                return Ok(Some(Data {
                    bytes: as_stored(part, s.preview.memory_pool())?,
                    left: Vec::new(),
                }));
            }
            with_edits(s, part, model, None, &[], warnings)
                .map(Some)
                .map_err(|e| format!("the model edits cannot be written into the data: {e}"))
        }
        Some(Source::Project { project, .. }) => {
            // (held until what is made of it is)
            let size = crate::cache_abf::path(s)?.and_then(|p| std::fs::metadata(p).ok());
            let _memory = WriteMemory::new(s.preview.memory_pool(), size.map_or(0, |m| m.len()))?;
            let cache = match &s.cache_abf {
                Some(_) => crate::cache_abf::read(s)?,
                None => bicraft_pbip::read_cache_abf(project).map_err(|e| e.to_string())?,
            };
            let Some(cache) = cache else {
                return Ok(None);
            };
            let newer = newest && crate::refresh::active_snapshot(s).is_some();
            let cached = match bicraft_pbix::read_data_model(&cache) {
                Ok(m) => m,
                Err(e) if newer => {
                    warnings.push(format!(
                        ".pbi/cache.abf cannot be read ({e}): the last refresh's rows are written without it"
                    ));
                    return Ok(None);
                }
                Err(e) => return Err(format!(".pbi/cache.abf cannot be read: {e}")),
            };
            // (what TMDL has no place for is the cache's)
            let aligned = |m: &SemanticModel| {
                let mut m = crate::newest_rows::aligned(m, &cached);
                if project.model_format == ModelFormat::Tmdl {
                    take_tmsl_only(&mut m, &cached);
                }
                m
            };
            let same = aligned(model) == cached;
            if same && !newer {
                return Ok(Some(Data {
                    bytes: cache.into(),
                    left: Vec::new(),
                }));
            }
            let kept = kept_rows(s, model, newest, warnings);
            let shaped = kept.as_ref().map(|k| k.shaped(model));
            let model = aligned(shaped.as_ref().unwrap_or(model));
            let mut package = bicraft_opc::Package::default();
            package.put(bicraft_pbix::DATA_MODEL, cache, true);
            let part = package
                .get(bicraft_pbix::DATA_MODEL)
                .ok_or("internal error: the package has no DataModel")?;
            let asked = crate::newest_rows::asked_otherwise(&cached, &model);
            let mut said = Vec::new();
            let mut written = with_edits(s, part, &model, kept.clone(), &asked, &mut said);
            if written.is_err() && !asked.is_empty() {
                // their queries do not run here: the rows shown are written, and said to be older
                said.clear();
                let model = crate::newest_rows::marked(&cached, &model, &|_| None);
                written = with_edits(s, part, &model, kept, &[], &mut said);
                let names: Vec<&str> = asked.iter().map(String::as_str).collect();
                said.push(format!(
                    "the rows written for {} are older than a parameter or a shared query they are read with: \
                     refresh the report, then save again",
                    crate::kept_rows::named(&names)
                ));
            }
            if written.is_ok() {
                warnings.extend(said);
            }
            written.map(Some).map_err(|e| {
                if e.contains(EXTERNAL) {
                    return format!("{REFRESH_FIRST}neither the last refresh's rows nor .pbi/cache.abf hold a table as it is defined now, and {e}");
                }
                format!(
                    "the project's model differs from the one in its .pbi/cache.abf in ways the data \
                         cannot follow ({e}); open the project in Power BI Desktop, refresh and save it so \
                         the cache matches, then convert again"
                )
            })
        }
        _ => Ok(None),
    }
}

/// The bytes of the stored `part` as they are, on the disk when they are many: counted in `pool` while they are read.
fn as_stored(
    part: &bicraft_opc::Part,
    pool: &'static bicraft_mem::Pool,
) -> Result<bicraft_opc::FileBytes, String> {
    let size = usize::try_from(part.len()).unwrap_or(usize::MAX);
    let lacks = |e: bicraft_mem::Refused| format!("the stored DataModel needs memory {e}");
    let Some(from) = part.stream() else {
        let _room = pool.reserve(bicraft_mem::Class::Io, size).map_err(lacks)?;
        return Ok(part.data.clone().into());
    };
    let dir = crate::preview::memory::spill_dir();
    let mut copy = match bicraft_env::aside::is_in_memory(&dir) {
        true => Growing::in_memory(),
        false => Growing::new(dir, crate::write_memory::part_held(pool)),
    };
    let mut room = pool.empty(bicraft_mem::Class::Io);
    let mut from = from.map_err(|e| e.to_string())?;
    let mut piece = vec![0u8; 1 << 20];
    loop {
        // (the disk took none of it, or no more)
        let held = if copy.holds(size) { size } else { piece.len() };
        room.grow(held.saturating_sub(room.bytes()), None, &mut |_| 0)
            .map_err(lacks)?;
        let n = from.read(&mut piece).map_err(|e| e.to_string())?;
        if n == 0 {
            return copy.finish().map_err(|e| e.to_string());
        }
        bicraft_env::deadline::check().map_err(|e| e.to_string())?;
        copy.put(piece.get(..n).unwrap_or_default())
            .map_err(|e| e.to_string())?;
    }
}

/// What the error of a table over a database or a web source says.
const EXTERNAL: &str = "external source, not evaluated";
/// What to do then: its rows are written once a refresh has read them.
const REFRESH_FIRST: &str = "refresh the report first, so that its data is read, then save again: ";

/// The `DataModel` `part` with the edits of `model` written in: the rows the edits need (a table
/// added, a calculated column) are those `kept` or computed as the save of an open PBIX computes them,
/// within the session's memory limit.
fn with_edits(
    s: &Session,
    part: &bicraft_opc::Part,
    model: &SemanticModel,
    kept: Option<std::sync::Arc<crate::kept_rows::Kept>>,
    asked: &[String],
    warnings: &mut Vec<String>,
) -> Result<Data, String> {
    let left = std::sync::Mutex::new(Vec::new());
    let ld = crate::pbix_struct::Load {
        pool: Some(s.preview.memory_pool()),
        kept: kept.clone(),
        left: Some(&left),
        asked: asked.to_vec(),
        told: s.writing.clone(),
        ..crate::pbix_struct::Load::files(s.data_root.as_deref())
    };
    let bytes = crate::pbix_struct::written_part(part, model, &ld).map_err(|e| {
        let said = e.strip_prefix(crate::pbix_struct::REFUSED);
        said.map_or_else(|| e.clone(), str::to_string)
    })?;
    let left = left.into_inner();
    let left = left.unwrap_or_else(std::sync::PoisonError::into_inner);
    warnings.extend(kept.iter().flat_map(|k| k.said()));
    let left = if kept.is_some() && !left.is_empty() {
        let names = left.iter().map(|l| match &l.column {
            None => l.table.clone(),
            Some(c) => format!("'{}'[{c}]", l.table),
        });
        let names: Vec<String> = names.collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        vec![format!(
            "bicraft cannot compute what {} hold(s) over the rows written: the values are those computed before, \
             refresh the file in Power BI Desktop",
            crate::kept_rows::named(&names)
        )]
    } else {
        left.iter().map(crate::pbix_struct::Left::said).collect()
    };
    Ok(Data { bytes, left })
}

/// The project's model with what a project file does not record taken from the cache's model:
/// the database and model object names (a project names them after itself), the
/// engine-internal `RowNumber-…` columns (TMDL leaves them out) and the spelling of property
/// names that differ only by letter case between serializations, and the columns of a calculated table
/// that lists none. None of it is user metadata.
pub(crate) fn align_with_cache(model: &SemanticModel, cached: &SemanticModel) -> SemanticModel {
    let mut out = model.clone();
    out.name.clone_from(&cached.name);
    match cached.extra.get("name") {
        Some(v) => {
            out.extra.insert("name".into(), v.clone());
        }
        None => {
            out.extra.shift_remove("name");
        }
    }
    align_keys(&mut out.extra, &cached.extra);
    for table in &mut out.tables {
        // a table renamed since is told by its lineage tag
        let tagged =
            |t: &&bicraft_model::Table| t.lineage_tag.is_some() && t.lineage_tag == table.lineage_tag;
        let named = |t: &&bicraft_model::Table| t.name == table.name;
        let stored = cached.tables.iter().find(tagged);
        let Some(c) = stored.or_else(|| cached.tables.iter().find(named)) else {
            continue;
        };
        align_keys(&mut table.extra, &c.extra);
        // a calculated table whose columns were never written: its expression defines them
        if table.columns.is_empty()
            && crate::preview::is_calculated(table)
            && table.partitions == c.partitions
        {
            table.columns.clone_from(&c.columns);
        }
        for column in &mut table.columns {
            if let Some(cc) = c.columns.iter().find(|x| x.name == column.name) {
                align_keys(&mut column.extra, &cc.extra);
            }
        }
        for measure in &mut table.measures {
            if let Some(cm) = c.measures.iter().find(|x| x.name == measure.name) {
                align_keys(&mut measure.extra, &cm.extra);
            }
        }
        if table.columns.iter().any(bicraft_model::Column::is_row_number) {
            continue;
        }
        let internal: Vec<_> = c
            .columns
            .iter()
            .filter(|col| col.is_row_number())
            .cloned()
            .collect();
        if !internal.is_empty() {
            table.columns.splice(0..0, internal);
        }
    }
    out
}

/// Gives a model read from TMDL what TMDL has no form for, from the cache's model: the ids of role
/// members and the sets of tables, and the line ends of texts.
fn take_tmsl_only(model: &mut SemanticModel, cached: &SemanticModel) {
    let members = |r: &bicraft_model::Role| -> Vec<Value> {
        let list = r.extra.get("members").and_then(Value::as_array);
        list.cloned().unwrap_or_default()
    };
    for role in &mut model.roles {
        let Some(c) = cached.roles.iter().find(|r| r.name == role.name) else {
            continue;
        };
        let known = members(c);
        let list = role.extra.get_mut("members").and_then(Value::as_array_mut);
        for m in list.into_iter().flatten().filter_map(Value::as_object_mut) {
            let same = known.iter().find(|k| k.get("memberName") == m.get("memberName"));
            if let Some(id) = same.and_then(|k| k.get("memberId"))
                && !m.contains_key("memberId")
            {
                m.insert("memberId".into(), id.clone());
            }
        }
    }
    for table in &mut model.tables {
        let Some(c) = cached.tables.iter().find(|t| t.name == table.name) else {
            continue;
        };
        if let Some(sets) = c.extra.get("sets")
            && !table.extra.contains_key("sets")
        {
            table.extra.insert("sets".into(), sets.clone());
        }
        take_values(&mut table.extra, &c.extra);
        take_line_ends(&mut table.partitions, &c.partitions, |p| &p.name);
        take_line_ends(&mut table.columns, &c.columns, |x| &x.name);
        take_line_ends(&mut table.measures, &c.measures, |m| &m.name);
    }
    take_values(&mut model.extra, &cached.extra);
    take_line_ends(&mut model.expressions, &cached.expressions, |e| &e.name);
}

/// [`take_line_ends`] for the properties of one object.
fn take_values(props: &mut Map<String, Value>, cached: &Map<String, Value>) {
    for (k, v) in props.iter_mut() {
        if let Some(c) = cached.get(k).filter(|c| same_but_line_ends(v, c)) {
            v.clone_from(c);
        }
    }
}

/// Replaces each of `items` by the one of its name in `cached` when they say the same but for the
/// line ends of their texts, which are the file's in TMDL (docs/formats/tmdl.md, "Expressions").
fn take_line_ends<T: serde::Serialize + Clone + PartialEq>(
    items: &mut [T],
    cached: &[T],
    name: impl Fn(&T) -> &String,
) {
    for item in items {
        if let Some(c) = cached.iter().find(|c| name(c) == name(item))
            && c != item
            && let (Ok(a), Ok(b)) = (serde_json::to_value(&*item), serde_json::to_value(c))
            && same_but_line_ends(&a, &b)
        {
            item.clone_from(c);
        }
    }
}

fn same_but_line_ends(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(a), Value::String(b)) => {
            // (a text with a line of three backticks loses the blanks at its end)
            let lines = |s: &str| -> Vec<String> {
                let lines = s.trim_end().split('\n');
                lines.map(|l| l.trim_end_matches('\r').to_string()).collect()
            };
            a == b || lines(a) == lines(b)
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_but_line_ends(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            let same = |(k, a): (&String, &Value)| b.get(k).is_some_and(|b| same_but_line_ends(a, b));
            a.len() == b.len() && a.iter().all(same)
        }
        _ => a == b,
    }
}

/// Renames the keys of `props` that `reference` spells with another letter case.
fn align_keys(props: &mut Map<String, Value>, reference: &Map<String, Value>) {
    let renames: Vec<(String, String)> = props
        .keys()
        .filter(|k| !reference.contains_key(*k))
        .filter_map(|k| {
            reference
                .keys()
                .find(|r| r.eq_ignore_ascii_case(k) && !props.contains_key(*r))
                .map(|r| (k.clone(), r.clone()))
        })
        .collect();
    for (from, to) in renames {
        if let Some(v) = props.shift_remove(&from) {
            props.insert(to, v);
        }
    }
}

/// Lists the source package parts the target does not carry (names only).
fn dropped_parts(package: &bicraft_opc::Package, warnings: &mut Vec<String>) {
    const CARRIED: [&str; 7] = [
        "Version",
        "[Content_Types].xml",
        "DataModel",
        "DataModelSchema",
        "DiagramLayout",
        "Settings",
        "Metadata",
    ];
    let mut dropped: Vec<&str> = package
        .parts
        .iter()
        .map(|p| p.name.as_str())
        .filter(|n| {
            !CARRIED.iter().any(|c| c.eq_ignore_ascii_case(n))
                && *n != bicraft_pbix::LEGACY_LAYOUT
                && !n.starts_with(bicraft_pbix::PBIR_PREFIX)
                && !n.starts_with(bicraft_pbix::STATIC_RESOURCES_PREFIX)
                && !n.starts_with("Report/CustomVisuals/")
                && !bicraft_pbix::is_copilot_part(n)
        })
        .collect();
    dropped.sort_unstable();
    dropped.dedup();
    if dropped.contains(&bicraft_pbix::SECURITY_BINDINGS) {
        warnings.push(
            "SecurityBindings was not carried over: it seals the parts of the last Desktop save; Desktop \
             writes a new one when it saves"
                .into(),
        );
        dropped.retain(|n| *n != bicraft_pbix::SECURITY_BINDINGS);
    }
    if !dropped.is_empty() {
        warnings.push(format!(
            "parts with no counterpart in the target were not carried over: {}",
            dropped.join(", ")
        ));
    }
}

fn check_file_target(path: &Path, overwrite: bool) -> Result<(), String> {
    if path.is_dir() {
        return Err(format!("{} is a folder", path.display()));
    }
    if path.exists() && !overwrite {
        return Err(format!(
            "{} already exists; pass \"overwrite\": true to replace it",
            path.display()
        ));
    }
    Ok(())
}

/// Writes the package to a temporary sibling, reads that file back as `file.open` does, then gives it its
/// name: the package is let go of once it is written, and a large `DataModel` stays in the file, so that it
/// is held once, until it is written.
fn write_package(path: &Path, mut package: bicraft_opc::Package) -> Result<Written, String> {
    let unsaved = |e: &std::io::Error| {
        format!(
            "{}: {}; nothing was saved",
            path.display(),
            bicraft_env::files::explain(e)
        )
    };
    // (gone again when nothing comes to be in it)
    let made = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map(|dir| bicraft_env::files::create_dirs(dir).map_err(|e| format!("{}: {e}", dir.display())));
    let _made = made.transpose()?;
    if std::fs::metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
        // (a device or a pipe is written to, not replaced)
        let bytes = package.to_bytes().map_err(|e| e.to_string())?;
        drop(package);
        let written = read_written(path, bicraft_opc::Package::read_bytes(&bytes))?;
        bicraft_env::files::replace(path, &bytes).map_err(|e| unsaved(&e))?;
        return Ok(written);
    }
    let r = crate::save::written_beside(path, &mut package).map_err(|e| match e {
        bicraft_opc::Error::Io(e) => unsaved(&e),
        e => e.to_string(),
    })?;
    drop(package);
    let mut written = read_written(path, open_written(r.temp_path()))?;
    let r = r.ready(None).map_err(|e| unsaved(&e))?;
    let put = bicraft_opc::FileSource::new(r.temp_path()).map_err(|e| unsaved(&e))?;
    r.put().map_err(|e| unsaved(&e))?;
    bicraft_env::deadline::placed();
    if let Source::Package { package, .. } = &mut written.source
        && package.has_deferred()
    {
        package
            .rebind_deferred(std::sync::Arc::new(put.renamed(path)))
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(written)
}

/// The package at `path`, a large `DataModel` left in the file.
fn open_written(path: &Path) -> Result<bicraft_opc::Package, bicraft_opc::Error> {
    bicraft_opc::Package::open_deferring_large(
        path,
        &crate::sandbox::package_limits(),
        bicraft_pbix::DATA_MODEL,
        crate::preview::left_in_file_from(),
    )
}

/// The package `back`, just written for `path`, with its model and its report as they read back.
fn read_written(
    path: &Path,
    back: Result<bicraft_opc::Package, bicraft_opc::Error>,
) -> Result<Written, String> {
    let back =
        back.map_err(|e| format!("internal check failed: the written package does not read back: {e}"))?;
    let model = crate::save::read_model(&back)
        .map_err(|e| format!("internal check failed: the written model does not read back: {e}"))?;
    let report = crate::turn::read_package(&back)
        .map_err(|e| format!("internal check failed: the written report does not read back: {e}"))?;
    Ok(Written {
        source: Source::Package {
            path: path.to_path_buf(),
            package: back,
        },
        model,
        report: Ok(report),
    })
}

/// `out/Sales.pbip` (or `out/Sales`) → (`out`, `Sales`).
pub(crate) fn project_target(path: &Path) -> Result<(PathBuf, String), String> {
    let name = path
        .file_stem()
        .and_then(|n| n.to_str())
        .ok_or("`path` names no file: give the project to write, e.g. folder/Sales.pbip")?
        .to_string();
    bicraft_pbip::validate_project_name(&name).map_err(|e| e.to_string())?;
    let dir = match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    Ok((dir, name))
}

/// Every file the new project will hold, relative to its folder (for the MAX_PATH guard).
fn project_file_list(
    name: &str,
    model: &SemanticModel,
    format: ModelFormat,
    report: &ReportOut,
    cache: bool,
    diagram: bool,
) -> Vec<String> {
    let report_dir = format!("{name}.Report");
    let model_dir = format!("{name}.SemanticModel");
    let mut files = match report {
        ReportOut::Pbir { report, .. } => crate::paths::project_files(name, model, format, Some(report)),
        ReportOut::Legacy { resources, .. } => {
            let mut f = crate::paths::project_files(name, model, format, None);
            f.retain(|p| !p.starts_with(&format!("{report_dir}/definition/")));
            f.push(format!("{report_dir}/report.json"));
            f.extend(resources.iter().map(|(p, _)| format!("{report_dir}/{p}")));
            f
        }
    };
    if cache {
        files.push(format!("{model_dir}/{}", bicraft_pbip::CACHE_ABF));
    }
    if diagram {
        files.push(format!("{model_dir}/{}", bicraft_pbip::DIAGRAM_LAYOUT));
    }
    files
}

/// What a new project carries besides the model and the report.
#[derive(Clone, Copy)]
struct ProjectExtras<'a> {
    /// `.pbi/cache.abf`.
    cache: Option<&'a bicraft_opc::FileBytes>,
    /// `diagramLayout.json`.
    diagram: Option<&'a str>,
    /// `.pbi/editorSettings.json`.
    editor: Option<&'a str>,
    /// The Copilot container files (`crate::copilot`).
    copilot: &'a [(String, Vec<u8>)],
}

/// Creates the project, whole or not at all.
fn write_project(
    dir: &Path,
    name: &str,
    model: &SemanticModel,
    format: ModelFormat,
    report: &ReportOut,
    extras: &ProjectExtras<'_>,
) -> Result<Written, String> {
    let ProjectExtras {
        cache,
        diagram,
        editor,
        copilot,
    } = *extras;
    let project = bicraft_pbip::create_whole(dir, name, |d| {
        let mut project = bicraft_pbip::create_project(d, name, model, format).map_err(|e| e.to_string())?;
        match report {
            ReportOut::Pbir { report, .. } => {
                bicraft_pbip::save_report(&project, report).map_err(|e| e.to_string())?;
            }
            ReportOut::Legacy { layout, resources } => {
                project = bicraft_pbip::write_legacy_report(&project, layout, resources)
                    .map_err(|e| e.to_string())?;
            }
        }
        if let Some(text) = diagram {
            bicraft_pbip::write_diagram_layout(&project, text).map_err(|e| e.to_string())?;
        }
        if let Some(text) = editor {
            bicraft_pbip::write_editor_settings(&project, text).map_err(|e| e.to_string())?;
        }
        if let Some(bytes) = cache {
            bicraft_pbip::write_cache_abf(&project, bytes).map_err(|e| e.to_string())?;
        }
        if !copilot.is_empty() {
            bicraft_pbip::write_copilot_files(&project, copilot).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .map_err(|e| format!("the project could not be written (nothing was kept): {e}"))?;
    bicraft_env::deadline::placed();
    let report = crate::turn::read_project(&project).map_err(|e| e.to_string());
    Ok(Written {
        source: Source::Project {
            path: dir.join(format!("{name}.pbip")),
            project,
        },
        model: model.clone(),
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_follow_format_then_extension() {
        let t = |f: Option<&str>, e: Option<&str>| target_of(f, e);
        assert_eq!(t(None, Some("pbix")).unwrap(), Some(Target::Pbix));
        assert_eq!(t(None, Some("pbit")).unwrap(), Some(Target::Pbit));
        assert_eq!(t(None, None).unwrap(), Some(Target::Pbip(ModelFormat::Tmdl)));
        assert_eq!(
            t(Some("PBIP-TMSL"), Some("pbip")).unwrap(),
            Some(Target::Pbip(ModelFormat::Tmsl))
        );
        assert_eq!(t(None, Some("txt")).unwrap(), None);
        assert_eq!(t(Some("xlsx"), Some("pbip")).unwrap(), None);
        assert!(t(Some("pbit"), Some("pbip")).is_err());
        assert!(t(Some("pbip"), Some("pbix")).is_err());
        assert!(t(Some("bim"), Some("pbit")).is_err());
        assert_eq!(t(Some("bim"), Some("json")).unwrap(), Some(Target::Bim));
        assert_eq!(t(Some("pbit"), Some("pbit")).unwrap(), Some(Target::Pbit));
    }
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod convert_tests;
