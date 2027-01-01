//! `model.refresh` on an open PBIX (ROADMAP M11.18, gap G50): bicraft refreshes the file's
//! import tables itself and writes the new rows into its `DataModel`, as Power BI Desktop's
//! Refresh does, so Desktop opens the file with the new data.
//!
//! - **Sources.** The stored model's `m` partitions run in bicraft's Power Query evaluator with
//!   the same rules as a PBIP refresh (`refresh.rs`): files only under `data_root`, connectors only
//!   when `allow_connectors` names them, the refresh's start time as the clock.
//! - **What is refreshed.** Every import and calculated table, or the `tables` named and what
//!   depends on them: calculated tables that read them are evaluated again, and a table whose
//!   calculated columns read them keeps its stored data columns and gets those columns
//!   recomputed (`origin: "stored"`). Other tables keep their storage files byte for byte.
//! - **Writing.** The structural writer replaces each refreshed table (`bicraft_pbix::structural`,
//!   [`DataModelEditor::write_refreshed`]): VertiPaq encoding, `H$`/`R$` system tables,
//!   partitions `State` 1 and `RefreshedTime` = `ModifiedTime` = the refresh time,
//!   `LASTCUBEDATACHANGE` raised (`docs/formats/metadata-sqlitedb.md`, "Refresh state").
//! - **Safety.** Nothing is written unless every table loads. The package is written to a
//!   temporary sibling, reopened with bicraft's reader (model, structure and row counts
//!   checked), then renamed over the file; any error leaves the file untouched.
//! - **Memory.** The stored part is read where it is, its backup never held. Each table is encoded
//!   once its rows are there and lets go of them ([`Load::memory`]). What each step takes
//!   (that reading, the rows of each table as it loads, the new files, the new part) is reserved
//!   against the process' memory limit (`BICRAFT_MEMORY_LIMIT`) before it is taken
//!   ([`WriteMemory`]): over the limit the refresh is refused before anything is written. The other
//!   tables are never decoded.
//!
//! See `docs/dev/mcp.md`, *Refreshing data*, and `docs/formats/datamodel-fresh.md`,
//! *Refresh of an existing PBIX*.

use bicraft_model::NameCase;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

use bicraft_data::connect::Connectors;
use bicraft_model::{SemanticModel, Table};
use bicraft_pbix::structural::DataModelEditor;
use serde_json::{Value, json};

use crate::pbix_struct::{Cols, Load};
use crate::write_memory::WriteMemory;
use crate::{Session, Source};

/// Days from 1601-01-01 (FILETIME) to 1899-12-30 (the refresh clock's epoch).
const FILETIME_TO_OLE_DAYS: i64 = 109_205;

/// What `model.refresh` hands over for a PBIX.
pub(crate) struct Request {
    pub wanted: Option<Vec<String>>,
    pub root: Option<PathBuf>,
    pub connectors: Connectors,
    /// The user's privacy levels (`Session::privacy`).
    pub privacy: crate::source_settings::UserPrivacy,
    pub connector_names: Vec<String>,
    pub logs: crate::refresh::StatementLogs,
    pub clock: i64,
    /// `utc_offset_minutes`: local time minus UTC (`None`: the process's local clock).
    pub offset_minutes: Option<i32>,
    pub refreshed_at: String,
    pub force: bool,
    pub backup: bool,
    /// Schema and data: each refreshed table's columns first follow its query's
    /// (`refresh_scope.rs`).
    pub schema: bool,
    /// `full`: every query runs again, none keeps its storage because its sources did not change
    /// (`refresh_cache.rs`).
    pub full: bool,
    /// How the tables with a refresh policy are treated (`refresh_ranges.rs`).
    pub policy: crate::refresh_ranges::Asked,
}

/// How a table takes part in the refresh.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Its `m` partitions run again.
    Import,
    /// A calculated table, evaluated again.
    Calculated,
}

fn is(source: &str, kind: &str) -> bool {
    source.eq_ignore_ascii_case(kind)
}

/// How `t` can be refreshed, or why not.
fn kind_of(t: &Table) -> Result<Kind, String> {
    if t.partitions.is_empty() {
        return Err("no partition".into());
    }
    if t.partitions.iter().all(|p| is(&p.source_type, "calculated")) {
        return Ok(Kind::Calculated);
    }
    if t.partitions
        .iter()
        .any(|p| is(&p.source_type, "calculationGroup"))
    {
        return Err("a calculation group holds no imported rows".into());
    }
    let ranges = t.extra.contains_key("refreshPolicy");
    if let Some(p) = t
        .partitions
        .iter()
        .find(|p| !is(&p.source_type, "m") && !(ranges && is(&p.source_type, "policyRange")))
    {
        return Err(format!(
            "partition source `{}` is not refreshed by bicraft",
            p.source_type
        ));
    }
    if t.partitions.iter().any(|p| {
        p.mode
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case("directQuery"))
    }) {
        return Err("DirectQuery partitions hold no imported rows".into());
    }
    Ok(Kind::Import)
}

fn find<'m>(m: &'m SemanticModel, name: &str) -> Option<&'m Table> {
    m.tables.iter().find(|t| t.name.same_name(name))
}

fn listed(list: &[String], name: &str) -> bool {
    list.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// What the refresh covers: the tables whose data is replaced (`refresh`: import tables run
/// again, calculated tables evaluated again), those that keep their stored data columns and get
/// their calculated columns recomputed (`stored`), what is skipped and why, and the calculated
/// columns that read refreshed data but cannot be recomputed (`stale`).
#[derive(Debug, Default)]
struct Plan {
    refresh: Vec<String>,
    stored: Vec<String>,
    skipped: Vec<Value>,
    stale: Vec<Value>,
}

fn plan(model: &SemanticModel, wanted: Option<&[String]>) -> Plan {
    let mut out = Plan::default();
    for t in &model.tables {
        let chosen = wanted.is_none_or(|w| listed(w, &t.name));
        if !chosen {
            continue;
        }
        // a refresh of the whole model leaves out a table whose Include in report refresh is off
        if wanted.is_none() && crate::refresh_scope::excluded(t) {
            out.skipped
                .push(json!({"table": t.name, "reason": crate::refresh_scope::EXCLUDED_REASON}));
            continue;
        }
        match kind_of(t) {
            Ok(_) => out.refresh.push(t.name.clone()),
            Err(reason) => {
                // a full refresh says nothing of a calculation group (it has no data to load)
                let quiet = wanted.is_none()
                    && t.partitions
                        .iter()
                        .any(|p| is(&p.source_type, "calculationGroup"));
                if !quiet {
                    out.skipped.push(json!({"table": t.name, "reason": reason}));
                }
            }
        }
    }
    if out.refresh.is_empty() {
        return out;
    }
    // What reads the refreshed tables, directly or not: calculated tables are evaluated again,
    // calculated columns of other tables recomputed over their stored rows.
    let stale = crate::recalc::readers(model, &out.refresh);
    out.refresh.extend(stale.tables);
    for (table, column) in &stale.columns {
        let Some(t) = find(model, table) else { continue };
        match kind_of(t) {
            Ok(_) if listed(&out.stored, table) => {}
            Ok(_) => out.stored.push(table.clone()),
            Err(reason) => out.stale.push(json!({
                "table": table,
                "column": column,
                "reason": format!("its table is not refreshed by bicraft ({reason})"),
            })),
        }
    }
    out
}

/// The refresh time as Windows FILETIME ticks.
fn filetime(clock_ms: i64) -> i64 {
    clock_ms
        .saturating_add(FILETIME_TO_OLE_DAYS.saturating_mul(86_400_000))
        .saturating_mul(10_000)
}

/// What the written file must read back as.
struct Expect<'a> {
    base: &'a SemanticModel,
    rows: Vec<(String, usize)>,
}

/// Reopens the written package with bicraft's reader: the model reads, has the same structure
/// as before (tables, columns, relationships, partitions), and every refreshed table has its
/// new row count. Returns the model read back.
fn verify(tmp: &Path, expect: &Expect<'_>) -> Result<SemanticModel, String> {
    let pkg = bicraft_opc::Package::open_deferring(
        tmp,
        &crate::sandbox::package_limits(),
        &[bicraft_pbix::DATA_MODEL],
    )
    .map_err(|e| format!("the written file does not open: {e}"))?;
    let part = pkg
        .get(bicraft_pbix::DATA_MODEL)
        .ok_or("the written file has no DataModel")?;
    let unread = |e: String| format!("the written DataModel does not read back: {e}");
    // (its blocks were compared as they were compressed; the file is by its CRC-32)
    let stored = crate::preview::store::StoredPart::of(part);
    let limits = bicraft_pbix::DataModelLimits::default();
    let by_ranges = crate::write_memory::by_ranges();
    let ranged = stored
        .source()
        .map(|s| DataModelEditor::open_stored(s, &by_ranges));
    let editor = match ranged {
        Some(Ok(editor)) => editor,
        _ => {
            let bytes = part.bytes().map_err(|e| e.to_string())?;
            DataModelEditor::open(&bytes, &limits).map_err(|e| unread(e.to_string()))?
        }
    };
    let back = editor.base().clone();
    // (a date table the refresh added has its row numbers from the writer)
    let mut base = std::borrow::Cow::Borrowed(expect.base);
    for t in &back.tables {
        let missing = |x: &&bicraft_model::Column| {
            x.is_row_number()
                && expect
                    .base
                    .table(&t.name)
                    .is_some_and(|b| !b.columns.iter().any(bicraft_model::Column::is_row_number))
        };
        if let Some(c) = t.columns.iter().find(missing)
            && let Some(b) = base.to_mut().table_mut(&t.name)
        {
            b.columns.insert(0, c.clone());
        }
    }
    let ch = bicraft_pbix::structural::diff(&base, &back);
    if !ch.is_empty() {
        return Err(format!(
            "the written model differs from the refreshed one: {}",
            serde_json::to_string(&ch).unwrap_or_default()
        ));
    }
    for (table, rows) in &expect.rows {
        let got = editor.row_count(table).map_err(|e| e.to_string())?;
        if got != Some(*rows as u64) {
            return Err(format!(
                "table '{table}' reads back {} rows, {rows} were written",
                got.map_or_else(|| "no".to_string(), |n| n.to_string())
            ));
        }
    }
    drop(editor);
    stored.settled().map_err(unread)?;
    Ok(back)
}

/// `model.refresh` on the open PBIX; see the module docs.
pub(crate) fn refresh(s: &mut Session, req: Request) -> Result<Value, String> {
    crate::history::over_the_file(s, |s| refresh_file(s, req))
}

fn refresh_file(s: &mut Session, req: Request) -> Result<Value, String> {
    let started = Instant::now();
    let Some(Source::Package { path, package }) = &s.source else {
        return Err("no PBIX is open".into());
    };
    if package.get(bicraft_pbix::DATA_MODEL_SCHEMA).is_some() {
        return Err(
            "a PBIT holds no data: model.refresh refreshes a PBIX or a PBIP project (save the template as a \
             .pbix in Power BI Desktop, or convert it with file.convert)"
                .into(),
        );
    }
    let part = package.get(bicraft_pbix::DATA_MODEL).ok_or(
        "this package has no DataModel (a report connected to a published semantic model): its data is \
         refreshed where the model lives",
    )?;
    // unsaved Data load options alone are applied, as Desktop applies them at the next refresh;
    // they stay unsaved (the refresh writes the file's own settings and model property)
    let options_only = crate::model_props::unsaved_options_only(s);
    if s.dirty && !options_only && !req.force {
        return Err(
            "the model has unsaved edits: save them first (file.save), or pass force: true to refresh the \
             file's saved model and keep the edits unsaved"
                .into(),
        );
    }
    if part.len() > bicraft_opc::MAX_PART_BYTES {
        return Err(bicraft_pbix::Error::DataModelTooLargeToWrite(part.len()).to_string());
    }
    let path = path.clone();
    let name = part.name.clone();
    let previous_bytes = std::fs::metadata(&path).map(|m| m.len()).ok();

    // What the refresh reads of the part is read where it is.
    let unrefreshed = |e: String| format!("nothing was refreshed, the file is unchanged: {e}");
    let stored = crate::preview::store::StoredPart::of(part);
    let (memory, editor) = WriteMemory::open(s.preview.memory_pool(), part, &stored).map_err(unrefreshed)?;
    let held = editor.base().clone();
    let mut base = held.clone();
    // schema and data: the file's saved model takes the queries' columns first; the tables whose
    // columns changed are then written whole with their new rows
    let mut schema_out = Value::Null;
    if req.schema {
        let r = crate::refresh_scope::Reader {
            root: req.root.as_deref(),
            connectors: req.connectors.clone(),
            privacy: req.privacy.clone(),
        };
        let sp = crate::refresh_scope::read(&base, req.wanted.as_deref(), &r)
            .map_err(|e| format!("nothing was refreshed, the file is unchanged: {e}"))?;
        let (changed, unchanged) = crate::refresh_scope::apply_plan(&mut base, &sp)
            .map_err(|e| format!("nothing was refreshed, the file is unchanged: {e}"))?;
        schema_out = json!({"tables": changed, "unchanged": unchanged});
        if schema_out["tables"] != json!([]) {
            let notes = crate::auto_date::follow(&held, &mut base, s.report.as_ref());
            if !notes.is_empty() {
                schema_out["auto_date_tables"] = json!(notes);
            }
        }
    }
    if let Some(w) = &req.wanted {
        for n in w {
            if find(&base, n).is_none() {
                return Err(crate::not_found::table(&base, n));
            }
        }
    }
    let mut plan = plan(&base, req.wanted.as_deref());
    if plan.refresh.is_empty() {
        let why: Vec<String> = plan
            .skipped
            .iter()
            .filter_map(|v| {
                Some(format!(
                    "{}: {}",
                    v.get("table")?.as_str()?,
                    v.get("reason")?.as_str()?
                ))
            })
            .collect();
        return Err(format!(
            "nothing to refresh: no import or calculated table{}",
            if why.is_empty() {
                String::new()
            } else {
                format!(" ({})", why.join("; "))
            }
        ));
    }

    // 1. Load and evaluate (nothing is written unless every table loads). The import tables load
    //    up to the model's `maxParallelismPerRefresh` at once (refresh_parallel.rs), one at a
    //    time while a connector logs its statements; each reserves its rows in the one budget
    //    shared by the loads, under a lock, so the total stays within the memory limit.
    let width = if req.logs.tracks() {
        1
    } else {
        // the session's model holds the unsaved parallel loading option
        crate::refresh_parallel::width(match &s.model {
            Some(m) if options_only => m,
            _ => &base,
        })
    };
    let admit = |table: &str, rows: usize, cols: &Cols| -> Result<(), String> {
        memory.table(table, rows, cols).map_err(unrefreshed)
    };
    let traces = Mutex::new(Vec::new());
    let halt = crate::refresh_parallel::Halt::of(s);
    let mut ld = Load {
        root: req.root.as_deref(),
        connectors: req.connectors.clone(),
        privacy: req.privacy.clone(),
        clock: Some(req.clock),
        offset_minutes: req.offset_minutes,
        stored: plan.stored.clone(),
        admit: Some(&admit),
        pool: None,
        memory: Some(&memory),
        traces: Some(&traces),
        parallel: width,
        emptied: None,
        kept: None,
        ranges: Vec::new(),
        halt: Some(&halt),
        told: s.writing.clone(),
        diagnostics: Some(&s.query_diagnostics),
        ..Load::default()
    };
    // the tables whose refresh policy is applied: the file's model takes the partitions of the day,
    // each knowing which of its rows are stored and which are read (refresh_ranges.rs)
    let day = ranges_of_the_day(s, &req.policy, &mut base, &editor, &mut plan, &ld)
        .map_err(|e| format!("nothing was refreshed, the file is unchanged: {e}"))?;
    ld.ranges = day.ranges;
    let policy_not_applied = day.not_applied;
    let mut warnings = day.warnings;
    let by_ranges = |n: &str| ld.ranges.iter().any(|r| r.table.eq_ignore_ascii_case(n));
    // the import tables whose query, options and sources did not change since the file's last
    // refresh, by this session or one before, keep their storage (refresh_cache.rs, refresh_kept.rs)
    let valid = crate::refresh_kept::entries(s, &path);
    let mut entries: Vec<crate::refresh_cache::Entry> = Vec::new();
    let mut reused: Vec<String> = day.whole;
    for name in plan.refresh.iter().filter(|n| !req.full && !by_ranges(n)) {
        let Some(t) = find(&base, name).filter(|t| kind_of(t) == Ok(Kind::Import)) else {
            continue;
        };
        let Some(e) = valid.iter().find(|e| e.table == t.name) else {
            continue;
        };
        if e.current(
            crate::refresh::table_fingerprint(&base, t),
            &ld.options_texts(&base, t),
        ) {
            reused.push(t.name.clone());
            warnings.extend(e.said.iter().cloned());
            entries.push(e.clone());
        }
    }
    let all: Vec<String> = plan
        .refresh
        .iter()
        .chain(&plan.stored)
        .filter(|n| !listed(&reused, n))
        .cloned()
        .collect();
    // the tables left keep what their rows were read from
    entries.extend(
        valid
            .iter()
            .filter(|e| !listed(&all, &e.table) && !listed(&reused, &e.table) && !by_ranges(&e.table))
            .cloned(),
    );
    if all.is_empty() {
        // every table kept its storage: the file is not written (unsaved options stay so)
        drop(editor);
        drop(stored);
        if options_only {
            crate::model_props::mark_options_only(s);
        }
        // as a project's: when its rows were read, not when that was found out
        let read_at = crate::refresh_info::load(s).and_then(|i| i.last_read());
        return Ok(json!({
            "path": path.display().to_string(),
            "format": "pbix",
            "refreshed_at": read_at.as_ref().unwrap_or(&req.refreshed_at),
            "tables": [],
            "kept": base.tables.len(),
            "reused": reused,
            "new_tables": [],
            "parallel_loads": width,
            "written": false,
            "skipped": plan.skipped,
            "stale": plan.stale,
            "not_computed": [],
            "connectors": req.connector_names,
            "statements": [],
            "bytes": previous_bytes,
            "previous_bytes": previous_bytes,
            "backup": Value::Null,
            "verified": false,
            "phases_ms": {"load": 0, "encode": 0, "write_verify": 0},
            "elapsed_ms": crate::pbix_struct::millis_since(started),
            "warnings": warnings,
            "policy_not_applied": policy_not_applied,
        }));
    }
    // The import tables loaded for the first time: a PBIX lists no earlier loads, so those the
    // file stored no rows for (written without rows, `empty_tables`, or never loaded).
    let new_tables: Vec<String> =
        if crate::editor_settings::get(s, crate::editor_settings::IMPORT) == Some(true) {
            all.iter()
                .filter(|n| !listed(&plan.stored, n))
                .filter(|n| find(&base, n).is_some_and(|t| kind_of(t) == Ok(Kind::Import)))
                .filter(|n| matches!(editor.row_count(n), Ok(None | Some(0))))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
    // The relationships from the sources go into the model the refresh writes, so the tables
    // written again store their ends as a relationship needs.
    let source_rels = source_relationships(s, &req, &mut base, &new_tables, &all);
    // what they were read by is what the file has
    crate::newest_rows::unmark(&mut base, &|n| listed(&plan.refresh, n));
    let changes = editor.changes_refreshing(&base, &all);
    let t_load = Instant::now();
    let gathered = crate::server_limits::stoppable(|| {
        crate::pbix_struct::gather(
            &changes,
            &base,
            &editor,
            crate::pbix_struct::Stored::Part(part),
            &ld,
        )
    });
    let stopped = || {
        format!(
            "nothing was refreshed, the file is unchanged: {}",
            crate::CANCELLED
        )
    };
    if s.is_cancelled() {
        return Err(stopped());
    }
    let mut gathered = gathered.map_err(|e| {
        let hint = if e.contains("external source, not evaluated") && req.connector_names.is_empty() {
            " (pass allow_connectors, e.g. [\"databricks\"], to let bicraft run it)"
        } else {
            ""
        };
        let e = e.strip_prefix(crate::pbix_struct::REFUSED).unwrap_or(&e);
        if e.starts_with("nothing was refreshed") {
            format!("{e}{hint}")
        } else {
            format!("nothing was refreshed, the file is unchanged: {e}{hint}")
        }
    })?;
    let load_ms = crate::pbix_struct::millis_since(t_load);
    for t in gathered.stats.iter().filter(|t| t.rows == 0 && t.origin == "m") {
        let before = editor.row_count(&t.name).ok().flatten().unwrap_or(0);
        let before = usize::try_from(before).unwrap_or(usize::MAX);
        warnings.extend(crate::refresh_cache::emptied_remark(&t.name, before, t.rows));
    }
    // what each loaded import table read, for the next refresh
    for (name, trace) in traces.lock().unwrap_or_else(PoisonError::into_inner).iter() {
        let Some(t) = find(&gathered.model, name).filter(|t| kind_of(t) == Ok(Kind::Import)) else {
            continue;
        };
        warnings.extend(crate::refresh_cache::remarks(&t.name, trace));
        if !listed(&all, name) || by_ranges(name) {
            continue;
        }
        let definition = crate::refresh::table_fingerprint(&gathered.model, t);
        if let Some(e) = crate::refresh_cache::Entry::recorded(
            &t.name,
            definition,
            &ld.options_texts(&gathered.model, t),
            trace,
        ) {
            entries.push(e);
        }
    }

    if let Some(at) = crate::refresh_info::filetime_iso(filetime(req.clock)) {
        crate::newest_rows::note_read(&mut gathered.model, &all, &at);
    }

    // 2. Encode and write the new DataModel.
    let t_write = Instant::now();
    ld.tell(crate::Writing::File);
    let room = memory
        .encoding(&gathered.data, &gathered.encoded, &gathered.model, &editor, &all)
        .map_err(unrefreshed)?;
    let count = |table: &str, column: &str, values: &bicraft_vertipaq::CodedColumn| {
        memory.written_again(table, column, values)
    };
    let editor = editor
        .with_encoding_room(room)
        .with_count(&count)
        .with_encoded(gathered.encoded);
    let made = crate::server_limits::stoppable(|| {
        editor
            .into_refreshed(
                &gathered.model,
                gathered.data,
                &gathered.partitions,
                &all,
                Some(filetime(req.clock)),
            )
            .map_err(|e| e.to_string())
    });
    if s.is_cancelled() {
        return Err(stopped());
    }
    let bytes = made
        .and_then(|bytes| stored.settled().map(|()| bytes))
        .map_err(|e| format!("nothing was refreshed, the file is unchanged: {e}"))?;
    warnings.extend(memory.told());
    memory.part_made();
    let stats = gathered.stats;
    let partition_rows = gathered.partitions;
    let by_policy = std::mem::take(&mut ld.ranges);
    let full = gathered.model;
    let Some(Source::Package { package, .. }) = &s.source else {
        return Err("no PBIX is open".into());
    };
    let mut out_pkg = package.clone();
    out_pkg.put_shared(&name, bytes);
    let encode_ms = crate::pbix_struct::millis_since(t_write);

    if s.is_cancelled() {
        return Err(stopped());
    }
    // 3. Write a temporary sibling, reopen it, then replace the file.
    let expect = Expect {
        base: &full,
        rows: stats.iter().map(|t| (t.name.clone(), t.rows)).collect(),
    };
    let t_verify = Instant::now();
    let read_back: RefCell<Option<SemanticModel>> = RefCell::new(None);
    let check = |tmp: &Path| -> Result<(), String> {
        let m =
            verify(tmp, &expect).map_err(|e| format!("nothing was refreshed, the file is unchanged: {e}"))?;
        if s.source
            .as_ref()
            .is_some_and(|src| crate::disk::changed(s.disk.as_ref(), src))
        {
            return Err(format!(
                "{} changed on the disk since it was opened: another program saved or replaced it. \
                 Nothing was refreshed; open it again to refresh the file as it is now",
                path.display()
            ));
        }
        *read_back.borrow_mut() = Some(m);
        Ok(())
    };
    let bak = if req.backup {
        Some(crate::save::backup_path(&path)?)
    } else {
        None
    };
    let (replaced, files) = bicraft_env::placed::during(|| {
        crate::save::replace_file_checked(&path, &mut out_pkg, bak.as_deref(), Some(&check))
    });
    replaced.map_err(|e| {
        if e.starts_with("nothing was refreshed") {
            e
        } else {
            format!("nothing was refreshed, the file is unchanged: {e}")
        }
    })?;
    let write_ms = crate::pbix_struct::millis_since(t_verify);
    let read_back = read_back.into_inner();

    // 4. The session reads the new file.
    let statements: Vec<Value> = req.logs.take();
    s.source = Some(Source::Package {
        path: path.clone(),
        package: out_pkg,
    });
    bicraft_env::pause::here("the project is let go, saved");
    crate::disk::wrote(s, &files);
    crate::history::refreshed(s, &held, read_back.as_ref());
    if s.dirty && !options_only {
        warnings.push(
            "the model has unsaved edits: the file's saved model was refreshed, the edits are still unsaved"
                .into(),
        );
    } else if let Some(mut m) = read_back {
        if options_only {
            keep_parallel_option(s.model.as_ref(), &mut m);
        }
        s.model = Some(m);
        s.model_error = None;
    }
    if options_only {
        warnings.push(
            "the Data load options changed are applied and still unsaved: file.save writes them".into(),
        );
        crate::model_props::mark_options_only(s);
    }
    s.refresh = Default::default();
    crate::refresh_kept::remember(s, &path, entries);
    let bytes_now = std::fs::metadata(&path).map(|m| m.len()).ok();
    let tables: Vec<Value> = stats
        .iter()
        .map(|t| {
            let mut v = json!({
                "table": t.name,
                "origin": t.origin,
                "rows": t.rows,
                "columns": t.columns,
                "partitions": t.partitions,
                "ms": t.millis,
            });
            if let Some(r) = by_policy.iter().find(|r| r.table.eq_ignore_ascii_case(&t.name)) {
                let rows = match partition_rows
                    .iter()
                    .find(|p| p.table.eq_ignore_ascii_case(&t.name))
                {
                    Some(p) => p
                        .rows
                        .iter()
                        .map(|n| usize::try_from(*n).unwrap_or(usize::MAX))
                        .collect(),
                    None => vec![t.rows],
                };
                v["policy"] = r.job.report(&r.job.state(&rows, &req.refreshed_at));
            }
            v
        })
        .collect();
    let kept = base.tables.iter().filter(|t| !listed(&all, &t.name)).count();
    let mut out = json!({
        "path": path.display().to_string(),
        "format": "pbix",
        "refreshed_at": req.refreshed_at,
        "tables": tables,
        "kept": kept,
        "reused": reused,
        "new_tables": new_tables,
        "parallel_loads": width,
        "written": true,
        "skipped": plan.skipped,
        "stale": plan.stale,
        "not_computed": [],
        "connectors": req.connector_names,
        "statements": statements,
        "bytes": bytes_now,
        "previous_bytes": previous_bytes,
        "backup": bak.map(|b| b.display().to_string()),
        "verified": true,
        "phases_ms": {"load": load_ms, "encode": encode_ms, "write_verify": write_ms},
        "elapsed_ms": crate::pbix_struct::millis_since(started),
        "warnings": warnings,
        "policy_not_applied": policy_not_applied,
    });
    if req.schema {
        out["schema"] = schema_out;
    }
    if let Some(p) = source_rels {
        out["source_relationships"] = p.json();
    }
    Ok(out)
}

/// What [`ranges_of_the_day`] found.
#[derive(Default)]
struct Day {
    ranges: Vec<crate::pbix_struct::RangeLoad>,
    /// The tables whose partitions are the same with nothing to read: their storage is kept.
    whole: Vec<String>,
    warnings: Vec<String>,
    /// The tables whose policy was not applied, never asked for.
    not_applied: Vec<String>,
}

/// Gives the tables of `plan` whose refresh policy is applied (`refresh_ranges.rs`) the partitions
/// of the day in `base`, with what each reads; one that cannot be refreshed leaves the plan.
fn ranges_of_the_day(
    s: &Session,
    asked: &crate::refresh_ranges::Asked,
    base: &mut SemanticModel,
    editor: &DataModelEditor<'_>,
    plan: &mut Plan,
    ld: &Load<'_>,
) -> Result<Day, String> {
    use crate::refresh_ranges::{Decision, decide, poll, ranged};
    let mut out = Day::default();
    let info = crate::refresh_info::load(s);
    let mut left: Vec<String> = Vec::new();
    let mut named = false;
    for name in &plan.refresh {
        let Some(at) = base.tables.iter().position(|t| t.name.same_name(name)) else {
            continue;
        };
        let Some(t) = base.tables.get(at).filter(|t| kind_of(t) == Ok(Kind::Import)) else {
            continue;
        };
        let times = info.as_ref().and_then(|i| i.table(&t.name));
        // the partitions in the order of the rows stored
        let held = match ranged(t) {
            true => {
                let read_at = |p: &str| crate::refresh_cached::read_at(info.as_deref(), &t.name, p);
                crate::refresh_cached::held(t, editor, read_at)?
            }
            false => None,
        };
        let polled = |source: &str, polling: &str, start: i64, end: i64| {
            if ld.halt.is_some_and(crate::refresh_parallel::Halt::stops) {
                return Err("not tried after another table's failure".to_string());
            }
            poll(base, t, (source, polling), (start, end), |e| {
                ld.untraced(base, &t.name, e)
            })
            .map_err(|e| {
                if let Some(h) = ld.halt {
                    h.note(&e);
                }
                format!(
                    "its polling expression: {}",
                    crate::datasrc::describe(&e, ld.root)
                )
            })
        };
        let job =
            match decide(t, held, false, asked, polled).map_err(|e| format!("table '{}': {e}", t.name))? {
                Decision::Plain => continue,
                Decision::NotApplied => {
                    out.warnings.push(crate::refresh::not_applied(&t.name));
                    out.not_applied.push(t.name.clone());
                    continue;
                }
                Decision::Skip(reason) => {
                    plan.skipped.push(json!({"table": t.name, "reason": reason}));
                    left.push(t.name.clone());
                    continue;
                }
                Decision::Ranges(job) => job,
            };
        named = true;
        out.warnings.extend_from_slice(job.warnings());
        if job.nothing_new() {
            out.whole.push(t.name.clone());
            continue;
        }
        let refreshed = job
            .refreshed()
            .map(|at| {
                times?
                    .partitions
                    .iter()
                    .filter_map(|p| p.refreshed)
                    .find(|x| crate::refresh_info::filetime_iso(*x).as_deref() == at)
            })
            .collect();
        let partitions = job.partitions(t);
        let table = t.name.clone();
        if let Some(t) = base.tables.get_mut(at) {
            // the query stays in the policy once no partition holds it
            crate::refresh_policy::keep_query(t, &job.source);
            t.partitions = partitions;
        }
        out.ranges.push(crate::pbix_struct::RangeLoad {
            table,
            job,
            refreshed,
        });
    }
    asked.named(named)?;
    plan.refresh.retain(|t| !listed(&left, t));
    Ok(out)
}

/// The relationships from the data sources of a PBIX refresh (File › Options › Data load,
/// `relationship_source.rs`), as a project's refresh applies them, applied to `base`, the model
/// the refresh writes: with the import option on, the sources' keys with a table of `new_tables`
/// at one end become relationships; with the update option on, the relationships imported so
/// follow their keys. A PBIX has no data snapshot to note them in, so the relationships imported
/// so are recorded in the model's annotation [`crate::relationship_source::ANNOTATION`]. A
/// relationship is added or moved only between tables this refresh writes again (`refreshed`),
/// whose columns are then stored as a relationship needs; any other is passed over with why.
/// `None` when neither option has anything to do.
fn source_relationships(
    s: &Session,
    req: &Request,
    base: &mut SemanticModel,
    new_tables: &[String],
    refreshed: &[String],
) -> Option<crate::relationship_source::Plan> {
    use crate::editor_settings::{IMPORT, REFRESH, get};
    use crate::relationship_source as rs;
    let import_keys = get(s, IMPORT) == Some(true);
    let follow_keys = get(s, REFRESH) == Some(true);
    let recorded = rs::annotated(base);
    if !((import_keys && !new_tables.is_empty()) || (follow_keys && !recorded.is_empty())) {
        return None;
    }
    let (keys, passed) = rs::read(
        base,
        &rs::Reader {
            connectors: &req.connectors,
            privacy: &req.privacy,
            root: req.root.as_deref(),
            clock: req.clock,
            offset_minutes: req.offset_minutes,
        },
    );
    let mut p = rs::plan(
        base,
        keys,
        passed,
        import_keys,
        follow_keys,
        new_tables,
        &recorded,
    );
    p.keep_between(refreshed);
    if !p.is_empty() {
        let after = p.recorded_after(&recorded, base);
        rs::apply(base, &p);
        rs::annotate(base, &after);
    }
    Some(p)
}

/// Gives the model read back after a refresh the session's unsaved parallel loading option
/// (`maxParallelismPerRefresh`), which the refresh does not write.
fn keep_parallel_option(session: Option<&SemanticModel>, m: &mut SemanticModel) {
    let p = crate::refresh_parallel::PROPERTY;
    match session.and_then(|o| o.extra.get(p)) {
        Some(v) => {
            m.extra.insert(p.into(), v.clone());
        }
        None => {
            m.extra.shift_remove(p);
        }
    }
}

#[cfg(test)]
#[path = "refresh_pbix_tests.rs"]
pub(crate) mod tests;
