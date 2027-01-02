//! `visual.export_data`: a visual's data to CSV or XLSX, as Power BI's "More options (...) >
//! Export data" does (`docs/formats/export-data.md`), and the report setting that allows it
//! (`report.settings {export_data}`: `report.json` `settings.exportDataMode`, the PBIR report
//! schema's values).
//!
//! Role: export csv excel
//!
//! - **Summarized data**: the fields of the visual in their order, aggregated as the visual
//!   aggregates them, under its filters, slicers and cross-filters; of a hierarchy, the levels the visual shows (G646).
//! - **Underlying data**: each aggregated column grouped instead of aggregated, and the data
//!   flattened as Microsoft Learn (same page) describes the underlying export, in BIcraft's
//!   reading: the other visible columns of each table that holds an aggregated column or a
//!   measure of the visual, and every visible measure of a table that holds one of its measures
//!   (`preview::export_rows`). A row per distinct combination of those columns, measures
//!   evaluated on each row. Only when the report allows it.
//! - **Applied filters**: an XLSX file starts with a row that names the filters applied to the
//!   visual (report, page and visual filters, slicers, the reader's selection), in BIcraft's own
//!   words (`Applied filters: Region is North; …`), as Microsoft Learn says Power BI's exported
//!   workbooks do; no row when no filter applies. A CSV file has none (its first row is the
//!   header). The result lists them as `applied_filters`.
//! - **Data with current layout** (XLSX only): the summarized data in the visual's shape. A
//!   matrix with column fields is a cross table: a header row per column field (each label
//!   merged over its values), then the row fields' and values' names, then a row per distinct
//!   combination of the row fields with each column key's values; other visuals are the
//!   summarized table. Microsoft Learn (same page) says both exports have the same granularity,
//!   only the shape differs, and limits this one to 150,000 data intersections (cells of
//!   values). No subtotal or total rows.
//! - **Limits** (Microsoft Learn, "Export data from visualizations", read 2026-11-06): at most
//!   30,000 rows to CSV and 150,000 to XLSX; past them the file holds the first rows and the
//!   result says `truncated`. A visual of columns only is read for its first rows in its order
//!   while the rows stream by (`preview::export_rows`), at any table size; its `total_rows` is
//!   null past the 2,000,000 distinct rows counted (G142). A visual with measures or
//!   aggregations the row-by-row evaluator computes, all over one table, past the general
//!   evaluator's combinations: in an order of its columns, its groups are found in that order
//!   and aggregated only until the first rows are made, at any table size (`total_rows` null
//!   when rows are left out); in an order of a value, every group is aggregated with its key and
//!   accumulators only and the first rows kept (G142). Its measures may be iterators over that
//!   table (`SUMX`, `AVERAGEX`, `COUNTX`, `MINX`, `MAXX`, over the table or
//!   `FILTER(table, predicate)`), `COUNTROWS` of that table or of a `FILTER`ed one,
//!   `CALCULATE` with filter arguments on its columns (a constant comparison, an `IN` list,
//!   `KEEPFILTERS`) and the arithmetic of those; a filter argument on a
//!   column the visual groups or filters by, or a key of a relationship, keeps the general
//!   evaluator's answer (G142). Other measures (time intelligence, such a filter argument, `IF`
//!   in an iterator, text results), past the general evaluator's combinations, when the grouping
//!   columns are in one table and the order is theirs: the groups are found in that order a batch
//!   at a time and the general evaluator computes only those, until the first rows are made or
//!   the export's time budget runs out (the rows made are written, with a warning; G142).
//! - CSV is UTF-8 with a byte order mark, CRLF lines, RFC 4180 quoting; a text (a value or a
//!   column's name) starting as a formula does (`cellformat::starts_formula`) gets a leading `'` so a
//!   spreadsheet does not run it, in a number whose format string writes such a text too.
//!   Its values are written as Power BI Desktop 2.160 writes them (`docs/formats/export-data.md`):
//!   `true` / `false`, dates and date-times as `yyyy-mm-dd hh:mm:ss` whatever their format
//!   string, a number with a format string formatted by it without digit-group separators (in
//!   `format_culture`, default the model's culture), one without as its exact text with a `.`.
//! - XLSX is a minimal SpreadsheetML workbook (ECMA-376: one sheet, inline strings, dates as
//!   serial numbers) written through `bicraft-opc`. A number or a date is shown by its format
//!   string (`bicraft_locale::cellformat`). What a spreadsheet's numbers would change is text: a
//!   date before March 1900, a whole number of more than 15 digits.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use bicraft_locale::cellformat::{unrun, without_bare_point};
use bicraft_render::chart_pack::gauge::scale_commas;
use bicraft_report::Report;
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_str, str_param};
use crate::preview::said::{self, Lacks};

/// Most rows written to a CSV file (Power BI's limit).
pub(crate) const CSV_ROWS: usize = 30_000;
#[cfg(test)]
thread_local! {
    /// Tests lower a CSV file's rows where the limit itself is not what they check.
    static CSV_LIMIT: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Lowers the rows of a file on this thread, or not (tests).
#[cfg(test)]
pub(crate) fn set_rows(rows: Option<usize>) {
    CSV_LIMIT.with(|c| c.set(rows));
}

/// Most rows of a CSV file ([`CSV_ROWS`], lower in some tests).
fn csv_rows() -> usize {
    #[cfg(test)]
    {
        CSV_LIMIT.with(std::cell::Cell::get).unwrap_or(CSV_ROWS)
    }
    #[cfg(not(test))]
    {
        CSV_ROWS
    }
}

/// Most rows written to an XLSX file (Power BI's limit).
pub(crate) const XLSX_ROWS: usize = 150_000;
/// The rows written between two looks at what ends the command.
const ROWS_AT_ONCE: usize = 4_096;
/// Most columns written.
const MAX_COLUMNS: usize = 1_000;
/// Most columns of a worksheet, most characters (UTF-16 units) of a cell and most digits of a number
/// (Microsoft Support, "Excel specifications and limits", as LibreOffice's: 16,384 columns).
const SHEET_COLUMNS: usize = 16_384;
const CELL_TEXT: usize = 32_767;
const CELL_DIGITS: usize = 15;

/// What a report lets its readers export (`settings.exportDataMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    Summarized,
    SummarizedAndUnderlying,
    None,
}

impl Mode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Mode::Summarized => "AllowSummarized",
            Mode::SummarizedAndUnderlying => "AllowSummarizedAndUnderlying",
            Mode::None => "None",
        }
    }

    pub(crate) fn parse(s: &str) -> Option<Mode> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "allowsummarized" | "summarized" => Mode::Summarized,
            "allowsummarizedandunderlying" | "summarized_and_underlying" | "underlying" => {
                Mode::SummarizedAndUnderlying
            }
            "none" => Mode::None,
            _ => return None,
        })
    }
}

/// The report's export setting; a report without one allows summarized data (what Desktop
/// writes for a new report).
pub(crate) fn mode_of(r: &Report) -> Mode {
    r.extra
        .get("settings")
        .and_then(|s| s.get("exportDataMode"))
        .and_then(Value::as_str)
        .and_then(Mode::parse)
        .unwrap_or(Mode::Summarized)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Csv,
    Xlsx,
}

/// Most bytes an export returns instead of writing them (no `out`, or a viewer's export).
pub const MAX_EXPORT_RETURN_BYTES: usize = 64 << 20;

/// A file an export made, returned instead of written: the command's answer (without `path`),
/// the name a browser saves it under, and its bytes ([`Session::export_view`]).
#[derive(Debug, Clone)]
pub struct ViewExport {
    pub result: Value,
    pub name: String,
    pub bytes: Vec<u8>,
}

/// The export's `out`: `None` when not given (the file comes back in the answer); an empty
/// value is an error, never a silent write in the working directory.
pub(crate) fn out_param(p: &Value, what: &str) -> Result<Option<PathBuf>, String> {
    match opt_str(p, "out")? {
        None => Ok(None),
        Some(o) if o.trim().is_empty() => Err(format!(
            "`out` is empty: give the {what} to write, or leave it out"
        )),
        Some(o) => Ok(Some(PathBuf::from(o))),
    }
}

/// Writes an export to `out` (the answer gets its `path`), or returns its bytes in the answer
/// (`name`, `media_type`, `data` in base64) when no `out` is given: nothing is written then, so
/// a read-only caller may run it (`docs/dev/auth.md`, "Roles").
pub(crate) fn deliver(e: ViewExport, out: Option<&Path>) -> Result<Value, String> {
    let ViewExport {
        mut result,
        name,
        bytes,
    } = e;
    match out {
        Some(out) => {
            write_file(out, &bytes)?;
            result["path"] = json!(out.display().to_string());
        }
        None => {
            if bytes.len() > MAX_EXPORT_RETURN_BYTES {
                return Err(format!(
                    "the file is {} bytes, more than an answer carries ({MAX_EXPORT_RETURN_BYTES}): give `out` to write it",
                    bytes.len()
                ));
            }
            let ext = name.rsplit('.').next().unwrap_or_default();
            result["name"] = json!(name);
            result["media_type"] = json!(media_type(ext));
            result["data"] = json!(bicraft_env::encode::base64(&bytes));
        }
    }
    Ok(result)
}

/// The media type of an exported file, by its extension.
fn media_type(ext: &str) -> &'static str {
    match ext {
        "csv" => "text/csv",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pdf" => "application/pdf",
        "md" => "text/markdown",
        "html" => "text/html",
        _ => "application/octet-stream",
    }
}

/// `visual.export_data {visual, page?, format?, kind?, out?}`.
pub(crate) fn visual_export_data(s: &Session, p: &Value) -> Result<Value, String> {
    let out = out_param(p, ".csv or .xlsx file")?;
    let e = export_data_on(s, &s.interactions, p, out.as_deref())?;
    deliver(e, out.as_deref())
}

/// `visual.export_data` under view state `view` (the session's, or a viewer's own): the file's
/// bytes and the answer, nothing written. `out` only decides the format by its extension.
pub(crate) fn export_data_on(
    s: &Session,
    view: &crate::Interactions,
    p: &Value,
    out: Option<&Path>,
) -> Result<ViewExport, String> {
    allow(p, &["page", "visual", "format", "kind", "out", "format_culture"])?;
    let visual = str_param(p, "visual")?;
    // this view's View as (a viewer's own on a server), for every evaluation below
    let _view_as = crate::call_scope::view_as(view.view_as().cloned());
    let ext = out
        .and_then(Path::extension)
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let format = match (opt_str(p, "format")?, ext.as_deref(), out) {
        (Some("csv"), _, _) | (None, Some("csv"), _) | (None, _, None) => Format::Csv,
        (Some("xlsx"), _, _) | (None, Some("xlsx"), _) => Format::Xlsx,
        (None, _, Some(_)) => {
            return Err(
                "`format` is required when `out` is not a .csv or .xlsx file (\"csv\" or \"xlsx\")".into(),
            );
        }
        (Some(f), _, _) => {
            return Err(format!(
                "unknown `format` `{}` (\"csv\" or \"xlsx\")",
                f.chars().take(40).collect::<String>()
            ));
        }
    };
    let (underlying, layout) = match opt_str(p, "kind")? {
        None | Some("summarized") => (false, false),
        Some("underlying") => (true, false),
        Some("current_layout") => (false, true),
        Some(k) => {
            return Err(format!(
                "unknown `kind` `{}` (\"summarized\", \"underlying\" or \"current_layout\")",
                k.chars().take(40).collect::<String>()
            ));
        }
    };
    // the culture of formatted numbers in a CSV file: Desktop writes them in its display
    // culture; BIcraft takes `format_culture`, else the model's, as report.render does
    let culture = match opt_str(p, "format_culture")? {
        None => None,
        Some(c) => match bicraft_locale::Locale::find(c) {
            Some(l) if !l.is_invariant() => Some(l),
            _ => {
                return Err(format!(
                    "unknown `format_culture` `{}` (a culture name such as \"fr-FR\")",
                    c.chars().take(40).collect::<String>()
                ));
            }
        },
    };
    if layout && format == Format::Csv {
        return Err(
            "the current layout is exported to XLSX only (a CSV file has no layout): give `format: \"xlsx\"` or a .xlsx `out`"
                .into(),
        );
    }
    let base = s
        .report
        .as_ref()
        .ok_or("no report is open (file.open a PBIX, PBIT or PBIP with a report)")?;
    if s.model.is_none() {
        return Err("the session has no model: there is no data to export".into());
    }
    let mode = mode_of(base);
    match (mode, underlying) {
        (Mode::None, _) => {
            return Err(
                "the report does not allow exporting data (report settings: exportDataMode is None; report.settings {export_data} changes it)"
                    .into(),
            );
        }
        (Mode::Summarized, true) => {
            return Err(
                "the report allows summarized data only (report settings: exportDataMode is AllowSummarized; report.settings {export_data: \"AllowSummarizedAndUnderlying\"} allows underlying data)"
                    .into(),
            );
        }
        _ => {}
    }
    // the visual, on the page given or the only page that has one of that name
    let page_key = opt_str(p, "page")?;
    let found: Vec<(&bicraft_report::Page, &bicraft_report::Visual)> = base
        .pages
        .iter()
        .filter(|pg| {
            page_key
                .is_none_or(|k| pg.name.eq_ignore_ascii_case(k) || pg.display_name.eq_ignore_ascii_case(k))
        })
        .flat_map(|pg| {
            pg.visuals
                .iter()
                .filter(|v| v.name == visual)
                .map(move |v| (pg, v))
        })
        .collect();
    let (page, v) = match found.as_slice() {
        [one] => *one,
        [] => {
            return Err(match page_key {
                Some(k) => format!("no visual `{visual}` on page `{k}`"),
                None => format!("no visual `{visual}` in the report"),
            });
        }
        _ => return Err(format!("several pages have a visual `{visual}`: give `page`")),
    };
    if v.fields.is_empty() {
        return Err(format!("visual `{visual}` has no fields: nothing to export"));
    }
    // the reader's state (slicer selections, cross-filters), as the visual shows it
    let effective = crate::interact::effective_shown(s, view, base);
    let data_report = effective.as_ref().map_or(base, |e| &e.data);
    let (page, v) = data_report
        .page(&page.name)
        .and_then(|pg| pg.visual(&v.name).map(|v| (pg, v)))
        .unwrap_or((page, v));
    if s.conceals(v) {
        return Err(crate::snapshot::CONCEALED.into());
    }
    // the levels it shows of a hierarchy drilled or not
    let drilled = crate::preview::at_drill_level(v);
    let v = drilled.as_ref().unwrap_or(v);
    let limit = match format {
        Format::Csv => csv_rows(),
        #[cfg(test)]
        Format::Xlsx if csv_rows() < CSV_ROWS => csv_rows(),
        Format::Xlsx => XLSX_ROWS,
    };
    let (d, hidden) = shown_only(crate::preview::export_rows(
        s,
        data_report,
        page,
        v,
        underlying,
        limit,
    ));
    crate::server_limits::still_time()?;
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        let why = d
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("the visual's data could not be computed");
        return Err(format!("cannot export visual `{visual}`: {why}"));
    }
    let columns: Vec<&Value> = d
        .get("columns")
        .and_then(Value::as_array)
        .map(|a| a.iter().take(MAX_COLUMNS).collect())
        .unwrap_or_default();
    let rows: &[Value] = d.get("rows").and_then(Value::as_array).map_or(&[], Vec::as_slice);
    let truncated = d.get("truncated").and_then(Value::as_bool).unwrap_or(false);
    // the visual's rows in all; null when the export stopped counting them (past
    // `total_rows_over` rows, `preview::export_rows`)
    let total = match d.get("total_rows") {
        Some(Value::Null) => None,
        t => Some(t.and_then(Value::as_u64).unwrap_or(rows.len() as u64)),
    };
    let more_than = d
        .get("total_rows_over")
        .and_then(Value::as_u64)
        .unwrap_or(limit as u64);
    let mut cols: Vec<Col> = columns.iter().map(|c| Col::of(c)).collect();
    // each column's format string: a CSV file writes formatted numbers as Desktop does
    let model = s.model.as_ref();
    let mut exported = v.clone();
    exported.fields = crate::preview::export_fields(s, v, underlying);
    // (what the visual hides, a calculation's input, is not exported)
    let mut kept = hidden.iter().map(|h| !h);
    exported.fields.retain(|_| kept.next().unwrap_or(true));
    let names = crate::snapshot::shown_names(s, &exported);
    for (c, (f, name)) in cols.iter_mut().zip(exported.fields.iter().zip(names)) {
        // (the visual's own format of the field, a percentage of the total: with the data)
        if c.format.is_none() {
            c.format = model.and_then(|m| format_of(m, &f.field));
        }
        // (a percentage of the total is named after it)
        if let Some(name) = name.filter(|_| f.show_as.is_none()) {
            c.name = name;
        }
    }
    let loc = culture.unwrap_or_else(|| {
        model
            .and_then(|m| m.culture.as_deref())
            .and_then(bicraft_locale::Locale::find)
            .unwrap_or_else(bicraft_locale::Locale::en_us)
    });
    // the role of each exported column
    let roles: Vec<&str> = exported
        .fields
        .iter()
        .map(|f| {
            let bound = v.fields.iter().find(|b| b.field == f.field);
            bound.map_or("Values", |b| b.role.as_str())
        })
        .collect();
    let applied = crate::preview::applied_filters(s, data_report, page, v);
    let note = (!applied.is_empty()).then(|| format!("Applied filters: {}", applied.join("; ")));
    let note = note.as_deref();
    let crossed = layout && v.visual_type.as_deref() == Some("pivotTable") && roles.contains(&"Columns");
    let rtl = crate::direction::visual_rtl(v, page, model.and_then(|m| m.culture.as_deref()));
    let own = |r: usize, c: usize| crate::preview::own_format(&d, r, c);
    // the columns of a cross table left out, and the texts cut to what a cell holds
    let (mut left_out, mut cut) = (0, 0);
    // why the rows or the columns of a cross table are not in the matrix's order
    let mut unordered = None;
    // the rows of a cross table left out: written and in all
    let mut cells_past = None;
    // (a file of 150,000 rows takes seconds to write)
    let stopped = || s.is_cancelled();
    let bytes = match format {
        Format::Csv => csv(&cols, rows, loc, &own, &stopped)?.into_bytes(),
        Format::Xlsx if crossed => {
            let order = AxisOrder {
                rows: axis_order(s, data_report, page, v, "Rows", &mut unordered),
                columns: axis_order(s, data_report, page, v, "Columns", &mut unordered),
            };
            let grid = cross_table(&cols, &roles, rows, &order, loc, &own);
            if grid.truncated {
                cells_past = Some((grid.rows.len(), grid.all));
            }
            left_out = grid.left_out;
            let book = xlsx(&Sheet {
                note,
                head: &grid.head,
                cols: &grid.cols,
                rows: &grid.rows,
                merges: &grid.merges,
                truncated: truncated || grid.truncated,
                rtl,
                loc,
                own: &|r, c| grid.formats.get(&(r, c)).copied(),
                stopped: &stopped,
            })?;
            cut = book.cut;
            book.bytes
        }
        Format::Xlsx => {
            let head = vec![cols.iter().map(|c| c.name.clone()).collect::<Vec<_>>()];
            let book = xlsx(&Sheet {
                note,
                head: &head,
                cols: &cols,
                rows,
                merges: &[],
                truncated,
                rtl,
                loc,
                own: &own,
                stopped: &stopped,
            })?;
            cut = book.cut;
            book.bytes
        }
    };
    let mut r = json!({
        "bytes": bytes.len(),
        "format": match format { Format::Csv => "csv", Format::Xlsx => "xlsx" },
        "kind": if underlying { "underlying" } else if layout { "current_layout" } else { "summarized" },
        "page": page.name,
        "visual": v.name,
        "columns": cols.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
        "rows": rows.len(),
        "total_rows": total,
        "limit": limit,
        "truncated": truncated || cells_past.is_some(),
        "export_data_mode": mode.as_str(),
        "applied_filters": applied,
    });
    // an export whose measures took longer than its time budget holds the rows made until then
    let stopped = d.get("stopped_after_s").and_then(Value::as_u64);
    if truncated {
        let file = match format {
            Format::Csv => "CSV",
            Format::Xlsx => "XLSX",
        };
        let has = match total {
            Some(t) => format!("{t}"),
            None => format!("more than {more_than}"),
        };
        r["warnings"] = json!([match stopped {
            Some(secs) => format!(
                "the visual's values took more than {secs} s to compute; the {file} file holds its first {} rows",
                rows.len()
            ),
            None => format!(
                "the visual has {has} rows; the {file} file holds the first {limit} (Power BI's limit)"
            ),
        }]);
    }
    let mut more = Vec::new();
    // a model has no row key: its rows equal in every column exported are one row of the file (G53)
    if underlying {
        match crate::preview::records::rows_exported(s, data_report, page, v).map(|n| (n, total)) {
            Ok((all, Some(left))) if all <= left => {}
            Ok((all, Some(left))) => {
                r["rows_behind"] = json!(all);
                more.push(format!(
                    "rows equal in every column are written once: of the {all} rows behind the visual, {left} are left"
                ));
            }
            Ok((_, None)) | Err(true) => {
                more.push("rows equal in every column are written once".to_string());
            }
            Err(false) => {}
        }
    }
    if let Some((written, all)) = cells_past {
        more.push(format!(
            "the matrix has {all} rows; the file holds the first {written} of them, {LAYOUT_CELLS} values at most (Power BI's limit)"
        ));
    }
    if let Some(why) = d.get("order_reason").and_then(Value::as_str) {
        more.push(format!(
            "the rows are in the order of their own values, not of the visual's axis: {why}"
        ));
    }
    more.extend(said::told(&d, &NOT_EXPORTED));
    if let Some(why) = unordered {
        more.push(format!(
            "the rows or the columns are not in the order of the matrix: {why}"
        ));
    }
    // (what it says of amounts past the largest one)
    let said = d.get("warnings").and_then(Value::as_array).into_iter().flatten();
    more.extend(said.filter_map(Value::as_str).map(str::to_string));
    if exported.fields.len() >= MAX_COLUMNS {
        more.push(format!("the file holds the first {MAX_COLUMNS} columns at most"));
    }
    if left_out > 0 {
        more.push(format!(
            "{left_out} column groups of the matrix were left out: a worksheet has at most {SHEET_COLUMNS} columns"
        ));
    }
    if cut > 0 {
        more.push(cut_note(cut));
    }
    if d.get("filters_ignored").and_then(Value::as_bool) == Some(true) {
        let why = d
            .get("filters_ignored_reason")
            .and_then(Value::as_str)
            .unwrap_or("");
        more.push(format!("some filters were not applied: {why}"));
    }
    if !more.is_empty() {
        if r.get("warnings").is_none() {
            r["warnings"] = json!([]);
        }
        if let Some(a) = r.get_mut("warnings").and_then(Value::as_array_mut) {
            a.extend(more.into_iter().map(Value::from));
        }
    }
    if let Some(past) = d.get(crate::preview::PAST_CURRENCY) {
        r[crate::preview::PAST_CURRENCY] = past.clone();
    }
    // Desktop's own default name for a visual's data
    let name = match format {
        Format::Csv => "data.csv",
        Format::Xlsx => "data.xlsx",
    };
    Ok(ViewExport {
        result: r,
        name: name.into(),
        bytes,
    })
}

/// Table result `d` without the columns the visual hides, and whether it hid each.
fn shown_only(mut d: Value) -> (Value, Vec<bool>) {
    let hidden: Vec<bool> = d
        .get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| c.get("hidden").and_then(Value::as_bool) == Some(true))
        .collect();
    if !hidden.contains(&true) {
        return (d, hidden);
    }
    let is_shown = |c: usize| hidden.get(c) != Some(&true);
    let keep = |row: &mut Value| {
        if let Some(cells) = row.as_array_mut() {
            let mut at = 0..cells.len();
            cells.retain(|_| at.next().is_none_or(is_shown));
        }
    };
    if let Some(columns) = d.get_mut("columns") {
        keep(columns);
    }
    if let Some(rows) = d.get_mut("rows").and_then(Value::as_array_mut) {
        rows.iter_mut().for_each(keep);
    }
    if let Some(formats) = d.pointer_mut("/formats/columns").and_then(Value::as_array_mut) {
        for f in formats {
            let c = f.get("c").and_then(Value::as_u64);
            if let Some(c) = c.and_then(|c| usize::try_from(c).ok()) {
                f["c"] = if is_shown(c) {
                    json!((0..c).filter(|i| is_shown(*i)).count())
                } else {
                    Value::Null
                };
            }
        }
    }
    (d, hidden)
}

/// What a visual can lack that an export does not write.
const NOT_EXPORTED: [Lacks; 3] = [Lacks::Totals, Lacks::Highlight, Lacks::Formatting];

/// Most data intersections (cells of values) a current-layout export writes (Microsoft Learn).
const LAYOUT_CELLS: usize = 150_000;

/// A matrix's data as a cross table: its header rows, its columns (row fields, then a value
/// per column key), its rows, the merged header cells (first row, first column, last column,
/// 0-based, of the header rows) and whether rows were left out.
struct Grid<'f> {
    head: Vec<Vec<String>>,
    cols: Vec<Col>,
    rows: Vec<Value>,
    merges: Vec<(usize, usize, usize)>,
    /// The values' own formats (a dynamic format string), by row and column.
    formats: HashMap<(usize, usize), &'f str>,
    truncated: bool,
    /// The matrix's rows, written or not.
    all: usize,
    /// The column keys past a worksheet's columns.
    left_out: usize,
}

/// The place of each row key and column key of a matrix, by its values ([`axis_order`]).
#[derive(Default)]
struct AxisOrder {
    rows: HashMap<String, usize>,
    columns: HashMap<String, usize>,
}

/// The order the matrix shows the members of an axis in: that of its column fields alone, or of its
/// row field with the values (a matrix sorted by a value sorts its rows by their totals). Empty for
/// several row fields, whose rows are exported in their order already.
fn axis_order(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &bicraft_report::Visual,
    axis: &str,
    unordered: &mut Option<String>,
) -> HashMap<String, usize> {
    let mut one = v.clone();
    let columns = axis == "Columns";
    one.fields
        .retain(|f| f.role == axis || (!columns && f.role != "Columns"));
    // the axis's fields first: their values are the row's first cells
    one.fields.sort_by_key(|f| f.role != axis);
    let fields = crate::preview::export_fields(s, &one, false);
    let n = one.fields.iter().filter(|f| f.role == axis).count();
    if n == 0 || (!columns && n > 1) || fields.len() < n {
        return HashMap::new();
    }
    let d = crate::preview::export_rows(s, report, page, &one, false, XLSX_ROWS);
    let mut why = match d.get("status").and_then(Value::as_str) {
        Some("ok") => said::told(&d, &NOT_EXPORTED).into_iter().next(),
        _ => Some(
            d.get("reason")
                .and_then(Value::as_str)
                .unwrap_or("not evaluated")
                .to_string(),
        ),
    };
    if why.is_none() && d.get("truncated").and_then(Value::as_bool) == Some(true) {
        why = Some("not every member was read".into());
    }
    *unordered = unordered.take().or(why);
    let rows = d
        .get("rows")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut out = HashMap::with_capacity(rows.len());
    for r in rows {
        let key: Vec<Value> = r
            .as_array()
            .map(|a| a.iter().take(n).cloned().collect())
            .unwrap_or_default();
        let at = out.len();
        out.entry(Value::from(key).to_string()).or_insert(at);
    }
    out
}

/// The cross table of a matrix's summarized `rows` (`roles` says which columns are row fields,
/// column fields and values): column keys and row keys as `order` places them, the others after
/// in the order they first appear. `own`: the values' own formats, by row and column of `rows`.
fn cross_table<'f>(
    cols: &[Col],
    roles: &[&str],
    rows: &[Value],
    order: &AxisOrder,
    loc: &bicraft_locale::Locale,
    own: &dyn Fn(usize, usize) -> Option<&'f str>,
) -> Grid<'f> {
    let pick = |want: &dyn Fn(&str) -> bool| -> Vec<usize> {
        (0..cols.len())
            .filter(|i| want(roles.get(*i).copied().unwrap_or("Values")))
            .collect()
    };
    let r_i = pick(&|r| r == "Rows");
    let c_i = pick(&|r| r == "Columns");
    let v_i = pick(&|r| r != "Rows" && r != "Columns");
    let key = |row: &Value, idx: &[usize]| -> Vec<Value> {
        idx.iter()
            .map(|i| row.get(*i).cloned().unwrap_or(Value::Null))
            .collect()
    };
    let mut col_keys: Vec<Vec<Value>> = Vec::new();
    let mut row_keys: Vec<Vec<Value>> = Vec::new();
    // the row of `rows` that holds the values of a row key and a column key
    let mut cells: HashMap<(usize, usize), usize> = Default::default();
    let mut col_at: HashMap<String, usize> = Default::default();
    let mut row_at: HashMap<String, usize> = Default::default();
    for (n, row) in rows.iter().enumerate() {
        let ck = key(row, &c_i);
        let rk = key(row, &r_i);
        let c = *col_at
            .entry(Value::from(ck.clone()).to_string())
            .or_insert_with(|| {
                col_keys.push(ck);
                col_keys.len() - 1
            });
        let r = *row_at
            .entry(Value::from(rk.clone()).to_string())
            .or_insert_with(|| {
                row_keys.push(rk);
                row_keys.len() - 1
            });
        cells.insert((r, c), n);
    }
    // each key's index as met, in the order they are written
    let placed = |keys: &[Vec<Value>], order: &HashMap<String, usize>| -> Vec<usize> {
        let mut at: Vec<usize> = (0..keys.len()).collect();
        if !order.is_empty() {
            at.sort_by_cached_key(|i| {
                keys.get(*i)
                    .and_then(|k| order.get(&Value::from(k.clone()).to_string()))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        at
    };
    let lead = r_i.len();
    let mut col_order = placed(&col_keys, &order.columns);
    let fit = SHEET_COLUMNS.saturating_sub(lead) / v_i.len().max(1);
    let left_out = col_order.len().saturating_sub(fit);
    col_order.truncate(fit);
    let row_order = placed(&row_keys, &order.rows);
    let per_row = (col_order.len() * v_i.len()).max(1);
    let keep = (LAYOUT_CELLS / per_row).min(row_keys.len());
    let truncated = keep < row_keys.len();
    let mut head = Vec::new();
    let mut merges = Vec::new();
    for (j, _) in c_i.iter().enumerate() {
        let mut line = vec![String::new(); lead];
        let col = c_i.get(j).and_then(|i| cols.get(*i));
        for (k, ck) in col_order.iter().filter_map(|c| col_keys.get(*c)).enumerate() {
            let first = lead + k * v_i.len();
            line.push(
                ck.get(j)
                    .zip(col)
                    .map(|(v, c)| shown(v, c, None, loc))
                    .unwrap_or_default(),
            );
            line.extend(std::iter::repeat_n(String::new(), v_i.len().saturating_sub(1)));
            if v_i.len() > 1 {
                merges.push((j, first, first + v_i.len() - 1));
            }
        }
        head.push(line);
    }
    let name = |i: &usize| cols.get(*i).map(|c| c.name.clone()).unwrap_or_default();
    let mut last: Vec<String> = r_i.iter().map(name).collect();
    let mut out_cols: Vec<Col> = r_i.iter().filter_map(|i| cols.get(*i).cloned()).collect();
    for _ in &col_order {
        last.extend(v_i.iter().map(name));
        out_cols.extend(v_i.iter().filter_map(|i| cols.get(*i).cloned()));
    }
    head.push(last);
    let mut formats = HashMap::new();
    let out_rows = row_order
        .iter()
        .take(keep)
        .enumerate()
        .map(|(at, r)| {
            let mut line = row_keys.get(*r).cloned().unwrap_or_default();
            for c in &col_order {
                match cells.get(&(*r, *c)) {
                    Some(n) => {
                        for i in &v_i {
                            if let Some(f) = own(*n, *i) {
                                formats.insert((at, line.len()), f);
                            }
                            let v = rows.get(*n).and_then(|row| row.get(*i));
                            line.push(v.cloned().unwrap_or(Value::Null));
                        }
                    }
                    None => line.extend(std::iter::repeat_n(Value::Null, v_i.len())),
                }
            }
            Value::from(line)
        })
        .collect();
    Grid {
        head,
        cols: out_cols,
        rows: out_rows,
        merges,
        formats,
        truncated,
        all: row_keys.len(),
        left_out,
    }
}

/// A value as the report shows it, by its own format `own` or its column's, in culture `loc`.
fn shown(v: &Value, col: &Col, own: Option<&str>, loc: &bicraft_locale::Locale) -> String {
    use bicraft_locale::vb;
    let format = own.or(col.format.as_deref());
    match v {
        Value::Null => String::new(),
        Value::String(s) => match col.date(s) {
            Some((x, _)) => format
                .and_then(|f| vb::format(vb::Value::Date(x), f, loc))
                .unwrap_or_else(|| iso_text(s)),
            None => s.clone(),
        },
        Value::Number(n) => format
            .filter(|f| number_format(f))
            .zip(number_of(n))
            .and_then(|(f, x)| {
                let f = &scale_commas(f);
                let t = vb::format(x, f, loc)?;
                Some(without_bare_point(t, f, loc.decimal))
            })
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| n.to_string()),
        other => other.to_string(),
    }
}

/// A number to format: a whole one with all its digits.
fn number_of(n: &serde_json::Number) -> Option<bicraft_locale::vb::Value<'static>> {
    use bicraft_locale::vb;
    match n.as_i64() {
        Some(n) => Some(vb::Value::Whole(n)),
        None => n.as_f64().map(vb::Value::Number),
    }
}

/// An ISO date or date-time as text: `1850-07-04`, `1850-07-04 06:30:00`.
fn iso_text(s: &str) -> String {
    s.replacen('T', " ", 1)
}

/// A column of the export: its header, whether it holds text only (else a text that reads as a date
/// is one), and the format string of its field.
#[derive(Clone)]
pub(crate) struct Col {
    pub(crate) name: String,
    text: bool,
    /// Its texts that write a date, among dates and numbers: they are texts still.
    dated: std::collections::HashSet<String>,
    format: Option<String>,
}

impl Col {
    /// The date that the value `s` is, its days and whether it has a time; `None`: a text.
    fn date(&self, s: &str) -> Option<(f64, bool)> {
        match self.text || self.dated.contains(s) {
            true => None,
            false => serial(s),
        }
    }

    /// A text column named `name`.
    pub(crate) fn text(name: &str) -> Col {
        Col {
            name: name.to_string(),
            text: true,
            dated: Default::default(),
            format: None,
        }
    }

    pub(crate) fn of(c: &Value) -> Col {
        let ty = c
            .get("data_type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        Col {
            name: c.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
            text: ty == "string" || ty == "text",
            dated: (c
                .get(crate::preview::DATED_TEXTS)
                .and_then(Value::as_array)
                .into_iter()
                .flatten())
            .filter_map(|t| t.as_str().map(str::to_string))
            .collect(),
            format: c
                .get("format_string")
                .and_then(Value::as_str)
                .filter(|f| !f.trim().is_empty())
                .map(|f| match c.get("visual_format") {
                    Some(Value::Bool(true)) => bicraft_render::visual_date_format(f).into_owned(),
                    _ => f.to_string(),
                }),
        }
    }
}

pub(crate) fn write_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    // (gone again when nothing comes to be in it)
    let made = path.parent().filter(|d| !d.as_os_str().is_empty()).map(|dir| {
        bicraft_env::files::create_dirs(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))
    });
    let _made = made.transpose()?;
    bicraft_env::files::replace(path, bytes).map_err(|e| {
        format!(
            "cannot write {}: {}",
            path.display(),
            bicraft_env::files::explain(&e)
        )
    })
}

/// A formatted number kept from being a formula: its sign is no harm, but the format string is the
/// file's and may write any text around the digits.
fn no_formula_number(t: String) -> String {
    let signed = t.starts_with(['+', '-']) && !t.contains(['=', '(', '|', '!', '@', '&']);
    if signed { t } else { unrun(&t).into_owned() }
}

/// A cell as CSV text (before quoting).
pub(crate) fn csv_text(v: &Value, col: &Col) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => n.to_string(),
        // a measure's column has no type: its texts are text all the same, but a date or a number
        // written as text keeps its sign
        Value::String(s) if !col.text && (serial(s).is_some() || s.parse::<f64>().is_ok()) => s.clone(),
        Value::String(s) => unrun(s).into_owned(),
        other => other.to_string(),
    }
}

/// A visual's cell as CSV text (before quoting), as Power BI Desktop writes it
/// (docs/formats/export-data.md): `true` / `false`; a date or date-time
/// `yyyy-mm-dd hh:mm:ss` whatever its format string; a number with a format string formatted
/// by it in culture `loc` without digit-group separators, one without as its shortest exact
/// text with a `.`; text as [`csv_text`]. `own`: the value's own format (a dynamic format string),
/// before the column's.
pub(crate) fn visual_csv_text(
    v: &Value,
    col: &Col,
    own: Option<&str>,
    loc: &bicraft_locale::Locale,
) -> String {
    use bicraft_locale::vb;
    match v {
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Number(n) => own
            .or(col.format.as_deref())
            .filter(|f| number_format(f))
            .zip(number_of(n))
            .and_then(|(f, x)| {
                // rounded as it is drawn
                let long = n.as_i64().is_some_and(|n| !fits_a_number(n));
                let drawn = n.as_f64().filter(|_| !long);
                let drawn = drawn.and_then(|x| bicraft_render::number_text_ungrouped(x, f, loc.name));
                if drawn.is_some() {
                    return drawn;
                }
                let f = &scale_commas(f);
                let t = vb::format_ungrouped(x, f, loc)?;
                Some(without_bare_point(t, f, loc.decimal))
            })
            .filter(|t| !t.is_empty())
            .map_or_else(|| n.to_string(), no_formula_number),
        Value::String(s) if col.date(s).is_some() => desktop_date_time(s),
        other => csv_text(other, col),
    }
}

/// Whether format string `f` formats numbers: a named number format (`General Number`,
/// `Currency`, `Fixed`, `Standard`, `Percent`, `Scientific`, whose letters would read as date
/// tokens) or a custom format that is not a date one.
fn number_format(f: &str) -> bool {
    let named = f.trim().to_ascii_lowercase();
    matches!(
        named.as_str(),
        "general number" | "currency" | "fixed" | "standard" | "percent" | "scientific"
    ) || !bicraft_locale::vb::is_date_format(f)
}

/// An ISO date or date-time (`2025-01-31`, `2025-01-31T13:45`) as Desktop's CSV writes it:
/// `2025-01-31 00:00:00`, `2025-01-31 13:45:00`.
fn desktop_date_time(s: &str) -> String {
    let (d, t) = s.split_once('T').unwrap_or((s, ""));
    let t = t.trim_end_matches('Z');
    let mut parts = t.split(':').filter(|p| !p.is_empty());
    let mut hms = [
        parts.next().unwrap_or("00"),
        parts.next().unwrap_or("00"),
        parts.next().unwrap_or("00"),
    ]
    .map(|p| p.to_string());
    for p in &mut hms {
        if p.len() == 1 {
            p.insert(0, '0');
        }
    }
    format!("{d} {}", hms.join(":"))
}

/// The format string of an exported field: a measure's or a column's; an aggregation of a
/// column keeps the column's (but counts, whose numbers are not the column's).
fn format_of(m: &bicraft_model::SemanticModel, f: &bicraft_report::FieldRef) -> Option<String> {
    use bicraft_report::FieldRef;
    let column = |table: &str, column: &str| {
        m.table(table)
            .and_then(|t| t.column(column))
            .and_then(|c| c.format_string.clone())
    };
    match f {
        FieldRef::Measure { table, measure } => m
            .table(table)
            .and_then(|t| t.measure(measure))
            .or_else(|| m.measure(measure).map(|(_, x)| x))
            .and_then(|x| x.format_string.clone()),
        FieldRef::Column { table, column: c } => column(table, c),
        FieldRef::Aggregation {
            table,
            column: c,
            function,
        } if !function.to_ascii_lowercase().contains("count") => column(table, c),
        FieldRef::Other { raw } => {
            let (table, hierarchy, level) = bicraft_report::query::hierarchy_level(raw)?;
            column(
                &table,
                &crate::hierarchy::level_column(m, &table, &hierarchy, &level)?,
            )
        }
        _ => None,
    }
}

pub(crate) fn csv_field(out: &mut String, s: &str) {
    if s.contains([',', '"', '\n', '\r']) {
        out.push('"');
        out.push_str(&s.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(s);
    }
}

/// Whether a file being written is still to be: an error once the command's time is over, or its caller left.
fn still_wanted(stopped: &dyn Fn() -> bool) -> Result<(), String> {
    crate::server_limits::still_time()?;
    match stopped() {
        true => Err(crate::CANCELLED.into()),
        false => Ok(()),
    }
}

/// The CSV file: a header row, then the rows (numbers formatted in culture `loc`, each by the
/// format `own` gives its row and column, else by its column's); an error once `stopped`.
fn csv<'f>(
    cols: &[Col],
    rows: &[Value],
    loc: &bicraft_locale::Locale,
    own: &dyn Fn(usize, usize) -> Option<&'f str>,
    stopped: &dyn Fn() -> bool,
) -> Result<String, String> {
    let mut out = String::from("\u{feff}");
    for (i, c) in cols.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        csv_field(&mut out, &unrun(&c.name));
    }
    out.push_str("\r\n");
    for (k, r) in rows.iter().enumerate() {
        if k.is_multiple_of(ROWS_AT_ONCE) {
            still_wanted(stopped)?;
        }
        let cells = r.as_array().map_or(&[][..], Vec::as_slice);
        for (i, c) in cols.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let cell = cells.get(i).unwrap_or(&Value::Null);
            if cell.as_str() == Some("") {
                // an empty text, unlike a blank, is written quoted (Desktop 2.160.1233.0)
                out.push_str("\"\"");
            } else {
                csv_field(&mut out, &visual_csv_text(cell, c, own(k, i), loc));
            }
        }
        out.push_str("\r\n");
    }
    Ok(out)
}

pub(crate) fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    escape_into(&mut o, s);
    o
}

/// [`xml_escape`] of `s` appended to `o`.
fn escape_into(o: &mut String, s: &str) {
    // most cells need no escape: copied at once
    let plain = s
        .bytes()
        .all(|b| b >= 0x20 && !matches!(b, b'&' | b'<' | b'>' | b'"' | b'_' | 0xEF));
    if plain {
        o.push_str(s);
        return;
    }
    for (i, c) in s.char_indices() {
        match c {
            // `_x0041_` stands for a character (ECMA-376 Part 1, §22.9.2.19): its first `_` is
            // written so itself where it is only text
            '_' if s.as_bytes().get(i..i.saturating_add(7)).is_some_and(
                |b| matches!(b, [_, b'x', hex @ .., b'_'] if hex.iter().all(u8::is_ascii_hexdigit)),
            ) =>
            {
                o.push_str("_x005F_");
            }
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            // as it is, a reader of XML takes it for a line feed (XML 1.0 §2.11)
            '\r' => o.push_str("&#13;"),
            // a character XML 1.0 cannot carry is spelled `_x0001_`
            c if (c < ' ' && !matches!(c, '\t' | '\n')) || matches!(c, '\u{fffe}' | '\u{ffff}') => {
                let _ = write!(o, "_x{:04X}_", u32::from(c));
            }
            c => o.push(c),
        }
    }
}

/// What a cell keeps of `s`, ended by `…`; `None` when it holds it whole.
pub(crate) fn cell_cut(s: &str) -> Option<String> {
    // a UTF-8 text has no more UTF-16 units than bytes
    if s.len() <= CELL_TEXT || s.encode_utf16().count() <= CELL_TEXT {
        return None;
    }
    let mut left = CELL_TEXT.saturating_sub(1);
    let mut kept: String = s
        .chars()
        .take_while(|c| match left.checked_sub(c.len_utf16()) {
            Some(n) => {
                left = n;
                true
            }
            None => false,
        })
        .collect();
    kept.push('…');
    Some(kept)
}

/// What an export says of `cut` texts that a cell does not hold.
pub(crate) fn cut_note(cut: usize) -> String {
    format!(
        "{cut} text(s) were cut: a cell holds at most {CELL_TEXT} characters (a CSV file holds them whole)"
    )
}

/// The spreadsheet column letters of 0-based column `i` (A, B, …, Z, AA, …).
pub(crate) fn col_letters(mut i: usize) -> String {
    let mut s = Vec::new();
    loop {
        s.push(b'A' + (i % 26) as u8);
        if i < 26 {
            break;
        }
        i = i / 26 - 1;
    }
    s.reverse();
    String::from_utf8(s).unwrap_or_default()
}

/// An ISO date or date-time (`2025-01-31`, `2025-01-31T13:45:00`) as a spreadsheet serial
/// number (days since 1899-12-30) and whether it has a time.
fn serial(s: &str) -> Option<(f64, bool)> {
    let (d, t) = s.split_once('T').unwrap_or((s, ""));
    let mut it = d.split('-');
    let (y, m, dd): (i64, i64, i64) = (
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    );
    if it.next().is_some() || !(1..=12).contains(&m) || !(1..=31).contains(&dd) || !(1..=9999).contains(&y) {
        return None;
    }
    // days from civil (Howard Hinnant's algorithm), then from 1899-12-30
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400);
    let yoe = yy - era * 400;
    let doy = (153 * mm + 2) / 5 + dd - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468 + 25_569;
    let mut frac = 0.0;
    let t = t.trim_end_matches('Z');
    if !t.is_empty() {
        let mut p = t.split(':');
        let h: f64 = p.next()?.parse().ok()?;
        let mi: f64 = p.next().unwrap_or("0").parse().ok()?;
        let se: f64 = p.next().unwrap_or("0").parse().ok()?;
        frac = (h * 3600.0 + mi * 60.0 + se) / 86_400.0;
    }
    Some((days as f64 + frac, frac != 0.0))
}

/// The first cell style after those every workbook has ([`workbook`]).
const FIRST_FORMAT: usize = 4;
/// Most formats of a workbook's own; past them a cell keeps the default one.
const MAX_FORMATS: usize = 200;
/// Most characters of text in a cell format, between quotes or after a backslash: Excel does not open a workbook where a
/// format has some 120 (seen with 100, G1106).
const FORMAT_TEXT: usize = 100;
/// The serial number of 1900-03-01: spreadsheets have no day before 1900, and count a 29 February
/// 1900 that never was, so those that follow Excel show the days before one off.
const FIRST_DATE: f64 = 61.0;
/// Rows whose texts and dates a column's width is taken from.
const WIDTH_ROWS: usize = 1_000;

/// What [`xlsx`] writes: one sheet `Data`.
pub(crate) struct Sheet<'a> {
    /// The applied filters' row, when there is one.
    pub(crate) note: Option<&'a str>,
    /// The header rows, bold.
    pub(crate) head: &'a [Vec<String>],
    pub(crate) cols: &'a [Col],
    pub(crate) rows: &'a [Value],
    /// Header cells joined: row, first and last column, 0-based, of the header rows.
    pub(crate) merges: &'a [(usize, usize, usize)],
    /// A last row notes that rows were left out.
    pub(crate) truncated: bool,
    /// The first column is at the right, as in a visual that reads from right to left.
    pub(crate) rtl: bool,
    /// The culture of the `Currency` format's symbol.
    pub(crate) loc: &'a bicraft_locale::Locale,
    /// The own format of the value at a row and a column (a dynamic format string).
    pub(crate) own: &'a dyn Fn(usize, usize) -> Option<&'a str>,
    /// Whether the caller left meanwhile.
    pub(crate) stopped: &'a dyn Fn() -> bool,
}

/// A workbook and how many of its texts were cut to what a cell holds.
pub(crate) struct Book {
    pub(crate) bytes: Vec<u8>,
    pub(crate) cut: usize,
}

/// The cell styles made for a workbook's formats, by format string and whether for a date.
#[derive(Default)]
struct Styles<'a> {
    formats: Vec<String>,
    known: HashMap<(&'a str, bool), Option<usize>>,
}

impl<'a> Styles<'a> {
    /// The style of format string `f`; `None` when a cell cannot show it. A date's format is taken
    /// for a time of day only when it shows no date.
    fn of(&mut self, f: &'a str, date: bool, time: bool, loc: &bicraft_locale::Locale) -> Option<usize> {
        use bicraft_locale::cellformat;
        if let Some(known) = self.known.get(&(f, date)) {
            return *known;
        }
        // (a visual reads the commas after the last decimal as those before the point)
        let read = if date { f.to_string() } else { scale_commas(f) };
        let style = cellformat::cell_format(&read, date, loc)
            .filter(|c| !time || cellformat::is_time_only(c))
            .filter(|c| text_in(c) <= FORMAT_TEXT)
            .and_then(|c| self.add(c));
        self.known.insert((f, date), style);
        style
    }

    /// The style of cell format `code`.
    fn add(&mut self, code: String) -> Option<usize> {
        let at = match self.formats.iter().position(|f| *f == code) {
            Some(at) => at,
            None if self.formats.len() >= MAX_FORMATS => return None,
            None => {
                self.formats.push(code);
                self.formats.len().saturating_sub(1)
            }
        };
        at.checked_add(FIRST_FORMAT)
    }
}

/// The characters of text that cell format `code` writes.
fn text_in(code: &str) -> usize {
    let (mut quoted, mut n) = (false, 0usize);
    let mut chars = code.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if !quoted => n = n.saturating_add(usize::from(chars.next().is_some())),
            _ => n = n.saturating_add(usize::from(quoted)),
        }
    }
    n
}

/// What the dates of a column are.
#[derive(Clone, Copy, Default, PartialEq)]
struct Dates {
    /// Times of day only (Power BI keeps them on 1899-12-30).
    time_only: bool,
    /// Some have a time.
    timed: bool,
}

/// What the dates of column `i` are, and its smallest and largest numbers.
fn scan_column(rows: &[Value], i: usize, col: &Col) -> (Dates, Option<(f64, f64)>) {
    let mut dates = Dates {
        time_only: true,
        timed: false,
    };
    let mut any = false;
    let mut range: Option<(f64, f64)> = None;
    for v in rows.iter().filter_map(|r| r.get(i)) {
        match v {
            Value::String(s) if !col.text => {
                if let Some((x, time)) = col.date(s) {
                    any = true;
                    dates.timed |= time;
                    dates.time_only &= (0.0..1.0).contains(&x);
                }
            }
            Value::Number(n) => {
                if let Some(x) = n.as_f64() {
                    range = Some(range.map_or((x, x), |(a, b)| (a.min(x), b.max(x))));
                }
            }
            _ => {}
        }
    }
    dates.time_only &= any;
    (dates, range)
}

/// Whether a cell's number holds every digit of whole number `n`.
fn fits_a_number(n: i64) -> bool {
    n.unsigned_abs().to_string().trim_end_matches('0').len() <= CELL_DIGITS
}

/// The places a text takes on its widest line, a Chinese or Japanese character two.
pub(crate) fn places(s: &str) -> usize {
    let line = |l: &str| {
        l.chars()
            .take(100)
            .map(|c| if c >= '\u{1100}' { 2 } else { 1 })
            .sum::<usize>()
    };
    s.lines().take(20).map(line).max().unwrap_or(0)
}

/// The `cols` of a sheet: each as wide as what it shows, within bounds. A number or a date wider than
/// its column would show as `###`.
fn widths(sheet: &Sheet<'_>, scans: &[(Dates, Option<(f64, f64)>)]) -> String {
    let mut out = String::from("<cols>");
    for (i, col) in sheet.cols.iter().enumerate() {
        // a label over several columns does not widen the first
        let over = |r: usize| sheet.merges.iter().any(|(row, a, _)| *row == r && *a == i);
        let head = sheet.head.iter().enumerate().filter(|(r, _)| !over(*r));
        let mut n = head
            .filter_map(|(_, line)| line.get(i))
            .map(|t| places(t))
            .max()
            .unwrap_or(0);
        for (r, row) in sheet.rows.iter().enumerate().take(WIDTH_ROWS) {
            if let Some(v) = row.get(i) {
                n = n.max(places(&shown(v, col, (sheet.own)(r, i), sheet.loc)));
            }
        }
        if let Some((a, b)) = scans.get(i).and_then(|s| s.1) {
            for x in [a, b] {
                n = n.max(places(&shown(&json!(x), col, None, sheet.loc)));
            }
        }
        let at = i.saturating_add(1);
        let width = n.clamp(8, 60).saturating_add(2);
        let _ = write!(
            out,
            "<col min=\"{at}\" max=\"{at}\" width=\"{width}\" customWidth=\"1\"/>"
        );
    }
    out.push_str("</cols>");
    if sheet.cols.is_empty() { String::new() } else { out }
}

/// The XLSX workbook of `data`: the applied filters' row, the header rows, the rows, and a last row
/// that notes a truncation.
pub(crate) fn xlsx(data: &Sheet<'_>) -> Result<Book, String> {
    let Sheet {
        note,
        head,
        cols,
        rows,
        merges,
        loc,
        ..
    } = *data;
    // about 40 bytes a cell: one allocation for most sheets
    let mut sheet = String::with_capacity(
        rows.len()
            .saturating_mul(cols.len().max(1))
            .saturating_mul(40)
            .saturating_add(4096)
            .min(64 << 20),
    );
    sheet.push_str(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<worksheet xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\">",
    );
    if data.rtl {
        sheet.push_str("<sheetViews><sheetView rightToLeft=\"1\" workbookViewId=\"0\"/></sheetViews>");
    }
    let scans: Vec<_> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| scan_column(rows, i, c))
        .collect();
    sheet.push_str(&widths(data, &scans));
    sheet.push_str("<sheetData>");
    let mut styles = Styles::default();
    let mut cut = 0usize;
    // each column's letters once, not once a cell
    let width = head
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .max(cols.len())
        .max(1);
    let letters: Vec<String> = (0..width).map(col_letters).collect();
    let letter = |i: usize| letters.get(i).map_or("A", String::as_str);
    // `<c r="{letters}{n}" s="{style}"`
    let open = |out: &mut String, letters: &str, n: usize, style: usize| {
        out.push_str("<c r=\"");
        out.push_str(letters);
        let _ = write!(out, "{n}\"");
        if style > 0 {
            let _ = write!(out, " s=\"{style}\"");
        }
    };
    let mut inline = |out: &mut String, letters: &str, n: usize, s: &str, style: usize| {
        open(out, letters, n, style);
        out.push_str(" t=\"inlineStr\"><is><t xml:space=\"preserve\">");
        match cell_cut(s) {
            Some(kept) => {
                cut = cut.saturating_add(1);
                escape_into(out, &kept);
            }
            None => escape_into(out, s),
        }
        out.push_str("</t></is></c>");
    };
    let mut n = 0usize;
    if let Some(t) = note {
        n += 1;
        let _ = write!(sheet, "<row r=\"{n}\">");
        inline(&mut sheet, "A", n, t, 0);
        sheet.push_str("</row>");
    }
    let head_top = n;
    for line in head {
        n += 1;
        let _ = write!(sheet, "<row r=\"{n}\">");
        for (i, t) in line.iter().enumerate() {
            if !t.is_empty() {
                inline(&mut sheet, letter(i), n, t, 3);
            }
        }
        sheet.push_str("</row>");
    }
    for (k, r) in rows.iter().enumerate() {
        if k.is_multiple_of(ROWS_AT_ONCE) {
            still_wanted(data.stopped)?;
        }
        n += 1;
        let _ = write!(sheet, "<row r=\"{n}\">");
        let cells = r.as_array().map_or(&[][..], Vec::as_slice);
        for (i, c) in cols.iter().enumerate() {
            let at = letter(i);
            let format = || (data.own)(k, i).or(c.format.as_deref());
            match cells.get(i).unwrap_or(&Value::Null) {
                Value::Null => {}
                Value::Number(x) if x.as_i64().is_some_and(|x| !fits_a_number(x)) => {
                    inline(&mut sheet, at, n, &x.to_string(), 0);
                }
                Value::Number(x) => {
                    let style = format().and_then(|f| styles.of(f, false, false, loc));
                    open(&mut sheet, at, n, style.unwrap_or(0));
                    let _ = write!(sheet, "><v>{x}</v></c>");
                }
                Value::Bool(b) => {
                    open(&mut sheet, at, n, 0);
                    let _ = write!(sheet, " t=\"b\"><v>{}</v></c>", u8::from(*b));
                }
                Value::String(s) => match c.date(s) {
                    Some((v, _)) => {
                        let dates = scans.get(i).map(|s| s.0).unwrap_or_default();
                        if v < FIRST_DATE && !dates.time_only {
                            inline(&mut sheet, at, n, &iso_text(s), 0);
                            continue;
                        }
                        let style = format()
                            .and_then(|f| styles.of(f, true, dates.time_only, loc))
                            .or_else(|| {
                                let time = bicraft_locale::cellformat::TIME;
                                dates.time_only.then(|| styles.add(time.into())).flatten()
                            })
                            .unwrap_or(if dates.timed { 2 } else { 1 });
                        open(&mut sheet, at, n, style);
                        let _ = write!(sheet, "><v>{v}</v></c>");
                    }
                    None => inline(&mut sheet, at, n, s, 0),
                },
                other => inline(&mut sheet, at, n, &other.to_string(), 0),
            }
        }
        sheet.push_str("</row>");
    }
    if data.truncated {
        n += 1;
        let _ = write!(sheet, "<row r=\"{n}\">");
        inline(
            &mut sheet,
            "A",
            n,
            &format!("Only the first {} rows were exported (row limit).", rows.len()),
            0,
        );
        sheet.push_str("</row>");
    }
    sheet.push_str("</sheetData>");
    if !merges.is_empty() {
        let _ = write!(sheet, "<mergeCells count=\"{}\">", merges.len());
        for (r, a, b) in merges {
            let _ = write!(
                sheet,
                "<mergeCell ref=\"{}{}:{}{}\"/>",
                col_letters(*a),
                r + head_top + 1,
                col_letters(*b),
                r + head_top + 1
            );
        }
        sheet.push_str("</mergeCells>");
    }
    sheet.push_str("</worksheet>");
    Ok(Book {
        bytes: workbook(vec![("Data", sheet)], &styles.formats)?,
        cut,
    })
}

/// A workbook of `sheets` (name, worksheet XML) in their order, written through `bicraft-opc`.
/// Cell styles: 0 general, 1 date, 2 date and time, 3 bold (headers), then one per format of
/// `formats`, from [`FIRST_FORMAT`]. The names are the caller's: at most 31 characters, unique,
/// without `[ ] : * ? / \`.
pub(crate) fn workbook(sheets: Vec<(&str, String)>, formats: &[String]) -> Result<Vec<u8>, String> {
    let mut types = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>"#,
    );
    let mut names = String::new();
    let mut rels = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (i, (name, _)) in sheets.iter().enumerate() {
        let n = i.saturating_add(1);
        let _ = write!(
            types,
            r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
        );
        let _ = write!(
            names,
            r#"<sheet name="{}" sheetId="{n}" r:id="rId{n}"/>"#,
            xml_escape(name)
        );
        let _ = write!(
            rels,
            r#"<Relationship Id="rId{n}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{n}.xml"/>"#
        );
    }
    types.push_str(
        r#"<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#,
    );
    let _ = write!(
        rels,
        r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
        sheets.len().saturating_add(1)
    );
    let mut pkg = bicraft_opc::Package::default();
    pkg.put("[Content_Types].xml", types.into_bytes(), false);
    pkg.put(
        "_rels/.rels",
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
            .to_vec(),
        false,
    );
    pkg.put(
        "xl/workbook.xml",
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{names}</sheets></workbook>"#
        )
        .into_bytes(),
        false,
    );
    pkg.put("xl/_rels/workbook.xml.rels", rels.into_bytes(), false);
    let (mut codes, mut styles) = (String::new(), String::new());
    if !formats.is_empty() {
        let _ = write!(codes, "<numFmts count=\"{}\">", formats.len());
        // the first number a workbook's own formats take
        for (n, f) in (164usize..).zip(formats) {
            let _ = write!(
                codes,
                "<numFmt numFmtId=\"{n}\" formatCode=\"{}\"/>",
                // (in an attribute an end of line would be read as a space)
                xml_escape(f).replace('\n', "&#10;")
            );
            let _ = write!(
                styles,
                "<xf numFmtId=\"{n}\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/>"
            );
        }
        codes.push_str("</numFmts>");
    }
    let count = formats.len().saturating_add(FIRST_FORMAT);
    pkg.put(
        "xl/styles.xml",
        format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{codes}<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="{count}"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="22" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/>{styles}</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#)
            .into_bytes(),
        false,
    );
    for (i, (_, xml)) in sheets.into_iter().enumerate() {
        pkg.put(
            &format!("xl/worksheets/sheet{}.xml", i.saturating_add(1)),
            xml.into_bytes(),
            false,
        );
    }
    // a big worksheet deflated on several threads
    pkg.to_bytes_with(&bicraft_opc::WriteOptions {
        parallel: true,
        ..bicraft_opc::WriteOptions::default()
    })
    .map_err(|e| format!("cannot write the workbook: {e}"))
}

/// The read-only commands a viewer's export runs without `out` ([`Session::export_view`]);
/// a view's Convert also runs [`VIEW_CONVERT`], its Redact a copy [`VIEW_REDACT`].
pub const VIEW_EXPORTS: [&str; 4] = [
    "visual.export_data",
    "report.export_pdf",
    "report.render",
    "model.document",
];

/// The command of a viewer's Convert (`{action: "convert", format}`): the view's saved file in
/// another format, written under the server's temporary folder and returned, never in the
/// workspace ([`Session::export_view`]).
pub const VIEW_CONVERT: &str = "file.convert";

/// The command of a viewer's Redact a copy (`{action: "redact", data?, texts?, pictures?}`): the view's saved file
/// redacted, written under the server's temporary folder and returned, never in the workspace
/// ([`Session::export_view`]).
pub const VIEW_REDACT: &str = "file.redact";

/// Why a reader under model roles gets no model documentation, no converted file and no redacted
/// copy: each holds the objects and rows those roles hide (docs/dev/server-mode.md, "Exports from the
/// viewer").
pub const ROLES_HIDE_EXPORT: &str = "model roles apply to you: the model documentation, a converted file and a redacted copy hold the objects and rows they hide, so they are not offered";

/// Whether a viewer page's action is an export (`{action: "export_data" | "export_pdf" |
/// "print" | "export_png" | "document" | "convert" | "redact", …}`, [`view_export_request`])
/// rather than a
/// `view.interact` action.
pub fn is_view_export(action: &Value) -> bool {
    matches!(
        action.get("action").and_then(Value::as_str),
        Some("export_data" | "export_pdf" | "print" | "export_png" | "document" | "convert" | "redact")
    )
}

/// The command and parameters of a viewer page's export (docs/dev/viewer.md, "Exports from the viewer"):
/// `{action: "export_data", page?, visual, kind?, format?: "csv"|"xlsx", format_culture?}` is
/// `visual.export_data`, `{action: "export_pdf", page?, pages?, hidden?, pdf_a?, high_contrast?, scroll?}`
/// is `report.export_pdf` of the page given (or the active one) for `pages` `"current"` or none,
/// of every page that is not hidden for `"all"`, of a 1-based range (`"1-3, 5"`) or of a list of
/// page names, with the options of the browser app's Export to PDF; `{action: "print", …}` is the
/// same PDF, which the browser prints. `{action: "export_png", page, high_contrast?, scroll?}` is
/// `report.render` of that page; `{action: "document", format?: "markdown"|"html"|"xlsx",
/// include_usage?, include_hidden?, m_source?}` is `model.document` as one file;
/// `{action: "convert", format?: "pbix"|"pbit"|"pbip-tmdl"|"pbip-tmsl"}` is [`VIEW_CONVERT`] of
/// the view's saved file; `{action: "redact", data?: bool, texts?: bool, pictures?: bool}` is
/// [`VIEW_REDACT`] of the view's saved file. Run it with [`Session::export_view`].
pub fn view_export_request(a: &Value) -> Result<(&'static str, Value), String> {
    let text = |k: &str| -> Result<Option<&str>, String> {
        match a.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(t)) => Ok(Some(t.as_str())),
            Some(_) => Err(format!("`{k}` must be a string")),
        }
    };
    match text("action")? {
        Some("export_data") => {
            let visual = text("visual")?.ok_or("`visual` is required")?;
            let format = match text("format")? {
                None | Some("csv") => "csv",
                Some("xlsx") => "xlsx",
                Some(_) => return Err("`format` must be \"csv\" or \"xlsx\"".into()),
            };
            let mut p = json!({"visual": visual, "format": format});
            if let Some(page) = text("page")? {
                p["page"] = json!(page);
            }
            if let Some(kind) = text("kind")? {
                p["kind"] = json!(kind);
            }
            if let Some(c) = text("format_culture")? {
                p["format_culture"] = json!(c);
            }
            Ok(("visual.export_data", p))
        }
        Some("export_png") => {
            let page = text("page")?.ok_or("`page` is required (the page to draw)")?;
            let mut p = json!({"page": page});
            match a.get("high_contrast") {
                None | Some(Value::Null) => {}
                Some(Value::Bool(b)) => p["high_contrast"] = json!(b),
                Some(_) => return Err("`high_contrast` must be true or false".into()),
            }
            // the viewer's scroll positions, checked by report.render
            if let Some(sc) = a.get("scroll").filter(|v| !v.is_null()) {
                p["scroll"] = sc.clone();
            }
            Ok(("report.render", p))
        }
        Some("document") => {
            let mut p = json!({});
            if let Some(f) = text("format")? {
                if !crate::model_doc::FORMATS.contains(&f) {
                    return Err(format!(
                        "`format` must be one of {}",
                        crate::model_doc::FORMATS.join(", ")
                    ));
                }
                p["format"] = json!(f);
            }
            for k in ["include_usage", "include_hidden"] {
                match a.get(k) {
                    None | Some(Value::Null) => {}
                    Some(Value::Bool(b)) => p[k] = json!(b),
                    Some(_) => return Err(format!("`{k}` must be true or false")),
                }
            }
            if let Some(m) = text("m_source")? {
                if !crate::model_doc::M_SOURCES.contains(&m) {
                    return Err(format!(
                        "`m_source` must be one of {}",
                        crate::model_doc::M_SOURCES.join(", ")
                    ));
                }
                p["m_source"] = json!(m);
            }
            Ok(("model.document", p))
        }
        Some("convert") => {
            let format = text("format")?.unwrap_or("pbix");
            if !crate::convert::VIEW_CONVERT_FORMATS.contains(&format) {
                return Err(format!(
                    "`format` must be one of {}",
                    crate::convert::VIEW_CONVERT_FORMATS.join(", ")
                ));
            }
            Ok((VIEW_CONVERT, json!({"format": format})))
        }
        Some("redact") => {
            let mut p = json!({});
            for k in ["data", "texts", "pictures"] {
                match a.get(k) {
                    None | Some(Value::Null) => {}
                    Some(Value::Bool(b)) => p[k] = json!(b),
                    Some(_) => return Err(format!("`{k}` must be true or false")),
                }
            }
            Ok((VIEW_REDACT, p))
        }
        Some("export_pdf" | "print") => {
            let page = text("page")?;
            let current = || page.map_or(json!("current"), |p| json!([p]));
            let pages = match a.get("pages") {
                None | Some(Value::Null) => current(),
                Some(Value::String(s)) if s == "current" => current(),
                Some(Value::String(s)) if s == "all" => json!("all"),
                // a 1-based range, as report.export_pdf reads it
                Some(Value::String(s))
                    if s.contains('-')
                        && s.chars()
                            .all(|c| c.is_ascii_digit() || matches!(c, '-' | ',' | ' ')) =>
                {
                    json!(s)
                }
                Some(Value::Array(names)) if names.iter().all(Value::is_string) => json!(names),
                Some(_) => {
                    return Err(
                        "`pages` must be \"current\", \"all\", a 1-based range (\"2-4\") or a list of page names"
                            .into(),
                    );
                }
            };
            let mut p = json!({"pages": pages});
            for k in ["hidden", "pdf_a", "high_contrast"] {
                match a.get(k) {
                    None | Some(Value::Null) => {}
                    Some(Value::Bool(b)) => p[k] = json!(b),
                    Some(_) => return Err(format!("`{k}` must be true or false")),
                }
            }
            // the viewer's scroll positions, checked by report.export_pdf
            if let Some(sc) = a.get("scroll").filter(|v| !v.is_null()) {
                p["scroll"] = sc.clone();
            }
            Ok(("report.export_pdf", p))
        }
        _ => Err(
            "unknown export (`export_data`, `export_pdf`, `print`, `export_png`, `document`, `convert` or `redact`)"
                .into(),
        ),
    }
}

impl Session {
    /// Runs one of [`VIEW_EXPORTS`], [`VIEW_CONVERT`] or [`VIEW_REDACT`] under a view state of
    /// its own instead of the session's [`Session::interactions`] (a viewer's slicers, selections
    /// and View as on a server, [`Session::snapshot_view`]) and returns the file instead of
    /// writing it: `out` is refused, the session is not changed and nothing is written in the
    /// workspace (a Convert and a Redact a copy write under the temporary folder and remove it).
    /// The command's own checks apply (the report's export setting; in server mode its policy
    /// and paths); under served model roles the model documentation, Convert and Redact a copy
    /// are refused ([`ROLES_HIDE_EXPORT`]). Whether the caller may run it
    /// ([`Session::view_export_check`]) is the caller's to ask.
    pub fn export_view(
        &self,
        view: &crate::Interactions,
        id: &str,
        params: &Value,
    ) -> Result<ViewExport, String> {
        let _within = self.within_limits([id]);
        let made = self
            .export_view_now(view, id, params)
            .map_err(crate::untold_sizes::error);
        // what there was no time for may be missing from it
        crate::server_limits::out_of_time(id).map_or(made, Err)
    }

    fn export_view_now(
        &self,
        view: &crate::Interactions,
        id: &str,
        params: &Value,
    ) -> Result<ViewExport, String> {
        let Some(cmd) = crate::find_command(id)
            .filter(|c| VIEW_EXPORTS.contains(&c.id) || c.id == VIEW_CONVERT || c.id == VIEW_REDACT)
        else {
            return Err(format!(
                "`{}` is not an export (`visual.export_data`, `report.export_pdf`, `report.render`, `model.document`, `file.convert` or `file.redact`)",
                id.chars().take(80).collect::<String>()
            ));
        };
        if params.get("out").is_some() {
            return Err("a view's export comes back to the viewer: `out` is not taken".into());
        }
        if matches!(cmd.id, "model.document" | VIEW_CONVERT | VIEW_REDACT)
            && crate::call_scope::served_now().is_some()
        {
            return Err(ROLES_HIDE_EXPORT.into());
        }
        if matches!(cmd.id, VIEW_CONVERT | VIEW_REDACT) {
            // the session's own saved file: no path is taken from the caller
            let run = || {
                if cmd.id == VIEW_REDACT {
                    crate::redact::redact_on(self, params)
                } else {
                    crate::convert::convert_on(self, params)
                }
            };
            return std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
                .unwrap_or_else(|_| Err(crate::refusal::fault(id, "")));
        }
        let params = crate::sandbox::prepare(self.server_config(), cmd, params)?;
        let run = || match cmd.id {
            "visual.export_data" => export_data_on(self, view, &params, None),
            "report.render" => crate::render::png_on(self, view, &params),
            "model.document" => crate::model_doc::document_on(self, &params),
            _ => crate::export_pdf::pdf_on(self, view, &params),
        };
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
            .unwrap_or_else(|_| Err(crate::refusal::fault(id, "")))
    }

    /// Whether a reader may run a view's export `id` with `params` ([`view_export_request`]):
    /// [`Session::reader_check`], except that a view's Convert and Redact a copy are open to
    /// readers, since they write nothing in the workspace and hold only (less of) the saved file
    /// a reader may already download ([`Session::export_view`] refuses them under model roles).
    pub fn view_export_check(&self, id: &str, params: &Value) -> Result<(), String> {
        if matches!(id, VIEW_CONVERT | VIEW_REDACT)
            && ["out", "to", "path"].iter().all(|k| params.get(*k).is_none())
        {
            return Ok(());
        }
        self.reader_check(id, params)
    }
}

#[cfg(test)]
#[path = "export_data_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "export_agree_tests.rs"]
mod agree_tests;
