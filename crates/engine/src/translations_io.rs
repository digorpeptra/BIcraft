//! Translation spreadsheets (G150): `translations.export` writes a model's translatable texts and
//! their translations to a CSV or XLSX file for translators, `translations.import` reads such a
//! file back and sets the translations in one undo step (`docs/formats/translations.md`).
//!
//! Role: export locale csv excel
//!
//! The layout is one row per translatable object and property, `Kind`, `Object`, `Property`,
//! `Default` (the model's own text) and one column per culture:
//!
//! - `Kind` is `model`, `table`, `column`, `measure`, `hierarchy`, `level`, `perspective`, and
//!   `role` or `expression` when a culture translates one;
//! - `Object` is the object's full name: the name of the model, a table, a perspective, a role or
//!   an expression; `'Table'[Name]` for a column, a measure or a hierarchy and
//!   `'Table'[Hierarchy].[Level]` for a level (`'` and `]` doubled, as in DAX);
//! - `Property` is `caption`, `description` or `display_folder`. Every object has a caption row
//!   (its default is the name); description and display-folder rows only where the object has
//!   one or a culture translates it.
//!
//! CSV is UTF-8 with a byte order mark, CRLF lines and RFC 4180 quoting. A cell that a
//! spreadsheet would run as a formula (it starts with `=`, `+`, `-` or `@`, after any `'`) is
//! written with one more `'` in front, and the import takes one `'` off such a cell, so every
//! text comes back exactly. XLSX cells are inline strings (never formulas): written as they are.
//!
//! The import matches rows by kind and full name (case-insensitive, as names are), adds the
//! cultures of new columns that hold at least one translation (a well-formed name; a language
//! BIcraft's locale tables lack needs its region and is reported in `warnings`), sets every non-empty cell, and reports rows whose
//! object no longer exists, rows whose `Default` no longer matches the model (stale: the source
//! text changed since the export) and cells it could not use. An empty cell changes nothing;
//! nothing is ever translated by the program.

use bicraft_daxlang::{bracket, quote_table};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;

use bicraft_data::CellValue;
use bicraft_model::SemanticModel;
use serde_json::{Value, json};

use crate::Session;
use crate::commands::model;
use crate::edit::{Edit, apply};
use crate::export_data::{Col, Sheet, ViewExport, cell_cut, cut_note, deliver, out_param, xlsx};
use crate::params::{allow, opt_bool, opt_str};
use crate::translations::{
    Captions, PROPERTIES, culture_index, cultures, hierarchies_of, name_of, resolve, set_translation,
};
use bicraft_locale::cellformat::starts_formula;

/// The fixed columns, in order.
const HEADER: [&str; 4] = ["Kind", "Object", "Property", "Default"];
/// Largest file read (CSV or XLSX).
const MAX_FILE_BYTES: usize = 32 << 20;
/// Longest `data` parameter: base64 of the largest file.
const MAX_DATA_CHARS: usize = MAX_FILE_BYTES / 3 * 4 + 256;
/// Most rows read.
const MAX_ROWS: usize = 200_000;
/// Most culture columns.
const MAX_CULTURES: usize = 200;
/// Longest translated text, in characters.
const MAX_TEXT_CHARS: usize = 32_768;
/// Most entries listed per kind of finding (the counts are always whole).
const MAX_LISTED: usize = 5_000;

// ---------------------------------------------------------------------------------------------
// The rows of a model
// ---------------------------------------------------------------------------------------------

/// One translatable object and property.
struct Row {
    kind: &'static str,
    /// The object path, as [`Captions::get`] takes it.
    path: Vec<(&'static str, String)>,
    object: String,
    property: &'static str,
    default: String,
}

/// The full name of an object path (`Object` column).
fn full_name(m: &SemanticModel, path: &[(&'static str, String)]) -> String {
    match path {
        [] => model_name(m),
        [(_, one)] => one.clone(),
        [(_, t), (_, x)] => format!("{}{}", quote_table(t), bracket(x)),
        [(_, t), (_, h), (_, l)] => format!("{}{}.{}", quote_table(t), bracket(h), bracket(l)),
        _ => String::new(),
    }
}

fn model_name(m: &SemanticModel) -> String {
    m.extra
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Model")
        .to_string()
}

fn text_of(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// A translatable object: its path, name, description and display folder (`None`: it has no
/// display folder); `optional` objects (roles, shared expressions) get rows only where a culture
/// translates them.
struct Object {
    path: Vec<(&'static str, String)>,
    name: String,
    description: String,
    folder: Option<String>,
    optional: bool,
}

/// Every translatable object of the model, in model order.
fn objects(m: &SemanticModel) -> Vec<Object> {
    let mut out = Vec::new();
    let mut push = |path: Vec<(&'static str, String)>,
                    description: Option<String>,
                    folder: Option<String>,
                    optional: bool| {
        let name = path.last().map_or_else(|| model_name(m), |(_, n)| n.clone());
        out.push(Object {
            path,
            name,
            description: description.unwrap_or_default(),
            folder,
            optional,
        });
    };
    push(Vec::new(), m.description.clone(), None, false);
    for t in &m.tables {
        let tp = vec![("table", t.name.clone())];
        push(tp.clone(), t.description.clone(), None, false);
        let child = |kind: &'static str, name: &str| {
            let mut p = tp.clone();
            p.push((kind, name.to_string()));
            p
        };
        for c in t.columns.iter().filter(|c| !c.is_row_number()) {
            let folder = Some(c.display_folder.clone().unwrap_or_default());
            push(child("column", &c.name), c.description.clone(), folder, false);
        }
        for x in &t.measures {
            let folder = Some(x.display_folder.clone().unwrap_or_default());
            push(child("measure", &x.name), x.description.clone(), folder, false);
        }
        for h in hierarchies_of(t).and_then(Value::as_array).into_iter().flatten() {
            let hp = child("hierarchy", name_of(h));
            push(
                hp.clone(),
                Some(text_of(h, "description")),
                Some(text_of(h, "displayFolder")),
                false,
            );
            for l in h.get("levels").and_then(Value::as_array).into_iter().flatten() {
                let mut lp = hp.clone();
                lp.push(("level", name_of(l).to_string()));
                push(lp, Some(text_of(l, "description")), None, false);
            }
        }
    }
    for x in m
        .extra
        .get("perspectives")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        push(
            vec![("perspective", name_of(x).to_string())],
            Some(text_of(x, "description")),
            None,
            false,
        );
    }
    for r in &m.roles {
        let d = r
            .extra
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string);
        push(vec![("role", r.name.clone())], d, None, true);
    }
    for e in &m.expressions {
        push(
            vec![("expression", e.name.clone())],
            e.description.clone(),
            None,
            true,
        );
    }
    out
}

/// The rows of the model: a caption row per object, description and display-folder rows where
/// the object has one or a culture translates it.
fn rows(m: &SemanticModel, caps: &[Captions]) -> Vec<Row> {
    let mut out = Vec::new();
    for o in objects(m) {
        let p: Vec<(&str, &str)> = o.path.iter().map(|(k, n)| (*k, n.as_str())).collect();
        let any = |prop: &str| caps.iter().any(|c| c.get(&p, prop).is_some());
        if o.optional && !PROPERTIES.iter().any(|(prop, _)| any(prop)) {
            continue;
        }
        let kind = o.path.last().map_or("model", |(k, _)| *k);
        let object = full_name(m, &o.path);
        let mut push = |property: &'static str, default: String| {
            out.push(Row {
                kind,
                path: o.path.clone(),
                object: object.clone(),
                property,
                default,
            });
        };
        push("caption", o.name.clone());
        if !o.description.is_empty() || any("description") {
            push("description", o.description.clone());
        }
        if let Some(f) = o.folder.clone()
            && (!f.is_empty() || any("display_folder"))
        {
            push("display_folder", f);
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Culture names
// ---------------------------------------------------------------------------------------------

/// A culture column's name checked against the model and BIcraft's locale tables: the model's
/// own spelling of a culture it has, else the table's spelling of a culture it lists, else the
/// name as given when the tables know its language or it names a region ([`with_region`]).
fn culture_name(m: &SemanticModel, given: &str) -> Result<String, String> {
    let given = given.trim();
    if let Some(i) = culture_index(m, given) {
        return Ok(cultures(m).get(i).map(name_of).unwrap_or(given).to_string());
    }
    crate::model_props::check_culture("culture", given)?;
    let norm = given.replace('_', "-");
    if let Some(l) = bicraft_locale::Locale::all()
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(&norm))
    {
        return Ok(l.name.to_string());
    }
    match bicraft_locale::Locale::find(&norm) {
        Some(l) if !l.is_invariant() => Ok(norm),
        _ => with_region(&norm).ok_or_else(|| {
            format!(
                "`{given}` is not a culture BIcraft knows: a language that is not in its locale tables needs a region, as in cy-GB"
            )
        }),
    }
}

/// A language with a region, and a script between them or not (`cy-GB`, `uz-Latn-UZ`, `es-419`), in
/// the usual case; `None` for any other name. A column header that is only a short word (`Old`)
/// is thus never taken for a language.
fn with_region(name: &str) -> Option<String> {
    let parts: Vec<&str> = name.split('-').collect();
    let (lang, script, region) = match parts.as_slice() {
        [l, r] => (*l, None, *r),
        [l, s, r] => (*l, Some(*s), *r),
        _ => return None,
    };
    let letters = |s: &str| s.chars().all(|c| c.is_ascii_alphabetic());
    let region_ok = (region.len() == 2 && letters(region))
        || (region.len() == 3 && region.chars().all(|c| c.is_ascii_digit()));
    if !region_ok || script.is_some_and(|s| s.len() != 4 || !letters(s)) {
        return None;
    }
    let mut out = lang.to_ascii_lowercase();
    if let Some(s) = script {
        let (first, rest) = s.split_at_checked(1)?;
        out.push('-');
        out.push_str(&first.to_ascii_uppercase());
        out.push_str(&rest.to_ascii_lowercase());
    }
    out.push('-');
    out.push_str(&region.to_ascii_uppercase());
    Some(out)
}

/// The cultures among `names` whose language BIcraft's locale tables lack, one warning each.
fn unknown_languages(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|n| bicraft_locale::Locale::find(n).is_none_or(|l| l.is_invariant()))
        .map(|n| format!("`{n}`: BIcraft does not know this language; check its spelling"))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Export
// ---------------------------------------------------------------------------------------------

/// The formula guard: a text a spreadsheet would run as a formula gets one more `'` in front.
fn guard(v: &str) -> Cow<'_, str> {
    if starts_formula(v.trim_start_matches('\'')) {
        Cow::Owned(format!("'{v}"))
    } else {
        Cow::Borrowed(v)
    }
}

/// The inverse of [`guard`].
fn unguard(v: &str) -> &str {
    match v.strip_prefix('\'') {
        Some(rest) if starts_formula(rest.trim_start_matches('\'')) => rest,
        _ => v,
    }
}

/// Whether `cell` is what a workbook's cell kept of the longer `text`.
fn is_cut_of(cell: &str, text: &str) -> bool {
    text.len() > cell.len() && cell.ends_with('…') && cell_cut(text).as_deref() == Some(cell)
}

fn csv_line(out: &mut String, cells: &[String]) {
    for (i, c) in cells.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        crate::export_data::csv_field(out, &guard(c));
    }
    out.push_str("\r\n");
}

fn string_list(p: &Value, key: &str) -> Result<Option<Vec<String>>, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) => {
            if a.len() > MAX_CULTURES {
                return Err(format!("`{key}` names more than {MAX_CULTURES} cultures"));
            }
            a.iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| format!("`{key}` must be a list of culture names"))
                })
                .collect::<Result<Vec<_>, _>>()
                .map(Some)
        }
        Some(_) => Err(format!(
            "`{key}` must be a list of culture names such as [\"fr-FR\"]"
        )),
    }
}

fn format_param(p: &Value, path: Option<&Path>, bytes: Option<&[u8]>) -> Result<&'static str, String> {
    let ext = path
        .and_then(|p| p.extension())
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match (opt_str(p, "format")?, ext.as_deref()) {
        (Some("csv"), _) => Ok("csv"),
        (Some("xlsx"), _) => Ok("xlsx"),
        (Some(f), _) => Err(format!("unknown `format` `{f}` (\"csv\" or \"xlsx\")")),
        (None, Some("xlsx")) => Ok("xlsx"),
        (None, Some("csv")) => Ok("csv"),
        (None, _) if bytes.is_some_and(|b| b.starts_with(b"PK\x03\x04")) => Ok("xlsx"),
        (None, _) => Ok("csv"),
    }
}

/// `translations.export {out?, format?, cultures?, missing_only?}`.
pub(crate) fn translations_export(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["out", "format", "cultures", "missing_only"])?;
    let out = out_param(p, ".csv or .xlsx file")?;
    let format = format_param(p, out.as_deref(), None)?;
    let missing_only = opt_bool(p, "missing_only")?.unwrap_or(false);
    let m = model(s)?;
    let names: Vec<String> = match string_list(p, "cultures")? {
        Some(list) => {
            let mut v: Vec<String> = Vec::new();
            for c in list {
                let n = culture_name(m, &c)?;
                if !v.iter().any(|x| x.eq_ignore_ascii_case(&n)) {
                    v.push(n);
                }
            }
            v
        }
        None => cultures(m).iter().map(|c| name_of(c).to_string()).collect(),
    };
    if names.is_empty() {
        return Err(
            "the model has no culture: name one in `cultures` (e.g. [\"fr-FR\"]) for an empty column, or add one with culture.add"
                .into(),
        );
    }
    // the translations of the cultures exported (a culture the model lacks has none)
    let caps: Vec<Option<Captions>> = names
        .iter()
        .map(|n| culture_index(m, n).and_then(|_| Captions::of(m, n).ok()))
        .collect();
    let all: Vec<Captions> = cultures(m)
        .iter()
        .filter_map(|c| Captions::of(m, name_of(c)).ok())
        .collect();
    let mut header: Vec<String> = HEADER.iter().map(|h| (*h).to_string()).collect();
    header.extend(names.iter().cloned());
    let mut lines: Vec<Vec<String>> = Vec::new();
    for r in rows(m, &all) {
        let path: Vec<(&str, &str)> = r.path.iter().map(|(k, n)| (*k, n.as_str())).collect();
        let values: Vec<String> = caps
            .iter()
            .map(|c| {
                c.as_ref()
                    .and_then(|c| c.get(&path, r.property))
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        if missing_only && values.iter().all(|v| !v.is_empty()) {
            continue;
        }
        let mut line = vec![r.kind.to_string(), r.object, r.property.to_string(), r.default];
        line.extend(values);
        lines.push(line);
    }
    let mut cut = 0;
    let bytes = match format {
        "xlsx" => {
            let cols: Vec<Col> = header.iter().map(|h| Col::text(h)).collect();
            let data: Vec<Value> = lines.iter().map(|l| json!(l)).collect();
            let book = xlsx(&Sheet {
                note: None,
                head: &[header.clone()],
                cols: &cols,
                rows: &data,
                merges: &[],
                truncated: false,
                rtl: false,
                loc: bicraft_locale::Locale::en_us(),
                own: &|_, _| None,
                stopped: &|| false,
            })?;
            cut = book.cut;
            book.bytes
        }
        _ => {
            let mut text = String::from("\u{feff}");
            csv_line(&mut text, &header);
            for l in &lines {
                csv_line(&mut text, l);
            }
            text.into_bytes()
        }
    };
    let mut result = json!({
        "format": format,
        "cultures": names,
        "rows": lines.len(),
        "missing_only": missing_only,
        "bytes": bytes.len(),
    });
    if cut > 0 {
        result["warnings"] = json!([cut_note(cut)]);
    }
    deliver(
        ViewExport {
            result,
            name: format!("translations.{format}"),
            bytes,
        },
        out.as_deref(),
    )
}

// ---------------------------------------------------------------------------------------------
// Reading a file
// ---------------------------------------------------------------------------------------------

/// The file's bytes: `path` or `data` (base64 or a `data:` URL).
fn file_bytes(p: &Value) -> Result<(Vec<u8>, Option<&Path>), String> {
    let path = opt_str(p, "path")?.filter(|s| !s.trim().is_empty());
    let data = opt_str(p, "data")?.filter(|s| !s.trim().is_empty());
    match (path, data) {
        (Some(_), Some(_)) => Err("give `path` or `data`, not both".into()),
        (None, None) => Err(
            "translations.import needs `path` (a .csv or .xlsx file) or `data` (its bytes in base64)".into(),
        ),
        (Some(path), None) => {
            let fp = Path::new(path);
            let len = std::fs::metadata(fp)
                .map_err(|e| format!("cannot read {}: {e}", fp.display()))?
                .len();
            if len > MAX_FILE_BYTES as u64 {
                return Err(format!(
                    "{} is {len} bytes; a translation file is read up to {} MB",
                    fp.display(),
                    MAX_FILE_BYTES >> 20
                ));
            }
            let bytes = std::fs::read(fp).map_err(|e| format!("cannot read {}: {e}", fp.display()))?;
            Ok((bytes, Some(fp)))
        }
        (None, Some(d)) => {
            if d.len() > MAX_DATA_CHARS {
                return Err(format!(
                    "`data` is longer than {MAX_DATA_CHARS} characters (a file up to {} MB)",
                    MAX_FILE_BYTES >> 20
                ));
            }
            let body = if d.get(..5).is_some_and(|h| h.eq_ignore_ascii_case("data:")) {
                d.split_once(',')
                    .map(|(_, b)| b)
                    .ok_or("a `data:` URL needs a comma")?
            } else {
                d
            };
            let bytes = bicraft_env::encode::unbase64(body.trim()).ok_or("`data` is not valid base64")?;
            Ok((bytes, None))
        }
    }
}

fn cell_text(v: &CellValue) -> String {
    match v {
        CellValue::Null => String::new(),
        CellValue::Text(s) => s.clone(),
        CellValue::Int(i) => i.to_string(),
        CellValue::Real(x) | CellValue::DateTime(x) => x.to_string(),
        CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        CellValue::Decimal(d) => (*d as f64 / 10_000.0).to_string(),
    }
}

/// The file's cells, row by row (the header first).
fn grid(bytes: &[u8], format: &str) -> Result<Vec<Vec<String>>, String> {
    let limits = bicraft_data::Limits {
        max_rows: MAX_ROWS.saturating_add(1),
        max_columns: MAX_CULTURES.saturating_add(HEADER.len()).saturating_add(50),
        max_cell_bytes: MAX_TEXT_CHARS.saturating_mul(4),
        ..bicraft_data::Limits::default()
    };
    let data = if format == "xlsx" {
        let b64 = bicraft_env::encode::base64(bytes);
        let expr = format!(
            "let Book = Excel.Workbook(Binary.FromText(\"{b64}\", BinaryEncoding.Base64), false), \
             Sheets = Table.SelectRows(Book, each [Kind] = \"Sheet\") \
             in if Table.IsEmpty(Sheets) then error \"the workbook has no worksheet\" else Sheets{{0}}[Data]"
        );
        bicraft_data::m::load_m(&expr, &limits).map_err(|e| format!("cannot read the workbook: {e}"))?
    } else {
        let opts = bicraft_data::csv::CsvOptions {
            has_header: false,
            infer_types: false,
            limits,
            ..bicraft_data::csv::CsvOptions::new()
        };
        bicraft_data::csv::read_csv(bytes, &opts).map_err(|e| format!("cannot read the CSV file: {e}"))?
    };
    let cols = data.columns();
    let n = cols.first().map_or(0, |c| c.values.len());
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        out.push(
            cols.iter()
                .map(|c| c.values.get(i).map(cell_text).unwrap_or_default())
                .collect(),
        );
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Import
// ---------------------------------------------------------------------------------------------

/// Reads `'Table'[Name]` or `Table[Name]` and an optional `.[Level]`: the table, then the names in
/// brackets. `None` when the text is not in that shape.
fn parse_qualified(s: &str) -> Option<(String, Vec<String>)> {
    let s = s.trim();
    let (table, mut rest) = if let Some(body) = s.strip_prefix('\'') {
        let mut t = String::new();
        let mut it = body.char_indices();
        let mut end = None;
        while let Some((i, c)) = it.next() {
            if c == '\'' {
                if body.get(i + 1..)?.starts_with('\'') {
                    t.push('\'');
                    it.next();
                } else {
                    end = Some(i + 1);
                    break;
                }
            } else {
                t.push(c);
            }
        }
        (t, body.get(end?..)?)
    } else {
        let at = s.find('[')?;
        (s.get(..at)?.trim().to_string(), s.get(at..)?)
    };
    let mut names = Vec::new();
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if !names.is_empty() {
            rest = rest.strip_prefix('.')?;
        }
        let body = rest.strip_prefix('[')?;
        let mut n = String::new();
        let mut it = body.char_indices();
        let mut end = None;
        while let Some((i, c)) = it.next() {
            if c == ']' {
                if body.get(i + 1..)?.starts_with(']') {
                    n.push(']');
                    it.next();
                } else {
                    end = Some(i + 1);
                    break;
                }
            } else {
                n.push(c);
            }
        }
        names.push(n);
        rest = body.get(end?..)?;
        if names.len() > 2 {
            return None;
        }
    }
    Some((table, names))
}

/// The `object` of a row, as [`resolve`] takes it.
fn row_object(kind: &str, object: &str) -> Result<Value, String> {
    let shape = || {
        format!(
            "`{object}` is not a full name such as 'Sales'[Amount] (or 'Table'[Hierarchy].[Level] for a level)"
        )
    };
    Ok(match kind {
        "model" => json!({}),
        "table" | "perspective" | "role" | "expression" => json!({kind: object.trim()}),
        "column" | "measure" | "hierarchy" => match parse_qualified(object) {
            Some((t, n)) if n.len() == 1 => {
                let name = n.first().cloned().unwrap_or_default();
                if t.is_empty() && kind == "measure" {
                    json!({"measure": name})
                } else {
                    json!({"table": t, kind: name})
                }
            }
            _ => return Err(shape()),
        },
        "level" => match parse_qualified(object) {
            Some((t, n)) if n.len() == 2 => json!({
                "table": t,
                "hierarchy": n.first().cloned().unwrap_or_default(),
                "level": n.get(1).cloned().unwrap_or_default(),
            }),
            _ => return Err(shape()),
        },
        _ => {
            return Err(format!(
                "unknown kind `{kind}` (model, table, column, measure, hierarchy, level, perspective, role, expression)"
            ));
        }
    })
}

/// The model's own text of `property` on the object at `path` (`Default` column).
fn default_of(list: &[Object], path: &[(&'static str, String)], property: &str) -> String {
    list.iter()
        .find(|o| o.path == path)
        .map(|o| match property {
            "caption" => o.name.clone(),
            "description" => o.description.clone(),
            _ => o.folder.clone().unwrap_or_default(),
        })
        .unwrap_or_default()
}

fn push_capped(list: &mut Vec<Value>, v: Value) {
    if list.len() < MAX_LISTED {
        list.push(v);
    }
}

/// `translations.import {path | data, format?, preview?}`.
pub(crate) fn translations_import(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["path", "data", "format", "preview"])?;
    let preview = opt_bool(p, "preview")?.unwrap_or(false);
    let (bytes, path) = file_bytes(p)?;
    let format = format_param(p, path, Some(&bytes))?;
    let m = model(s)?;
    let cells = grid(&bytes, format)?;
    let Some((head, body)) = cells.split_first() else {
        return Err(
            "the file is empty: its first row should be Kind, Object, Property, Default and the cultures"
                .into(),
        );
    };
    if body.len() > MAX_ROWS {
        return Err(format!("the file has more than {MAX_ROWS} rows"));
    }
    let col = |name: &str| head.iter().position(|h| h.trim().eq_ignore_ascii_case(name));
    let (Some(kind_at), Some(object_at), Some(property_at)) = (col("Kind"), col("Object"), col("Property"))
    else {
        return Err(format!(
            "the first row must name the columns Kind, Object and Property (then Default and one column per culture); it has: {}",
            head.iter().take(20).cloned().collect::<Vec<_>>().join(", ")
        ));
    };
    let default_at = col("Default");
    // the culture columns
    let mut columns: Vec<(usize, String)> = Vec::new();
    let mut ignored: Vec<Value> = Vec::new();
    for (i, h) in head.iter().enumerate() {
        if [Some(kind_at), Some(object_at), Some(property_at), default_at].contains(&Some(i)) {
            continue;
        }
        let h = h.trim();
        if h.is_empty() {
            continue;
        }
        if crate::model_props::check_culture("culture", &h.replace('_', "-")).is_err()
            && culture_index(m, h).is_none()
        {
            push_capped(&mut ignored, json!({"column": h, "reason": "not a culture name"}));
            continue;
        }
        let name = culture_name(m, h).map_err(|e| format!("column `{h}`: {e}"))?;
        if columns.iter().any(|(_, c)| c.eq_ignore_ascii_case(&name)) {
            return Err(format!("the culture `{name}` has two columns"));
        }
        columns.push((i, name));
    }
    if columns.is_empty() {
        return Err("the file has no culture column (a column named like fr-FR after Default)".into());
    }
    if columns.len() > MAX_CULTURES {
        return Err(format!("the file has more than {MAX_CULTURES} culture columns"));
    }
    let before: HashMap<String, Captions> = columns
        .iter()
        .filter_map(|(_, c)| Captions::of(m, c).ok().map(|cap| (c.to_ascii_lowercase(), cap)))
        .collect();
    let defaults = objects(m);
    let mut next = m.clone();
    let mut changes: Vec<Value> = Vec::new();
    let mut changed = 0usize;
    let mut unchanged = 0usize;
    let mut unknown: Vec<Value> = Vec::new();
    let mut stale: Vec<Value> = Vec::new();
    let mut invalid: Vec<Value> = Vec::new();
    let mut duplicates: Vec<Value> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    let (mut n_unknown, mut n_stale, mut n_invalid, mut n_dup) = (0usize, 0usize, 0usize, 0usize);
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut read = 0usize;
    for (i, r) in body.iter().enumerate() {
        let row = i.saturating_add(2);
        let get = |at: usize| r.get(at).map(String::as_str).unwrap_or_default();
        if r.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        read += 1;
        let kind = get(kind_at).trim().to_ascii_lowercase();
        let object = get(object_at);
        let property = get(property_at).trim().to_ascii_lowercase();
        let Some((_, key)) = PROPERTIES.iter().find(|(n, _)| *n == property) else {
            n_invalid += 1;
            push_capped(
                &mut invalid,
                json!({"row": row, "kind": kind, "object": object, "reason": format!("unknown property `{property}` (caption, description or display_folder)")}),
            );
            continue;
        };
        let steps = match row_object(&kind, object).and_then(|o| resolve(m, Some(&o))) {
            Ok(steps) => steps,
            Err(e) => {
                let (list, n) = if e.starts_with("unknown kind") || e.contains("is not a full name") {
                    (&mut invalid, &mut n_invalid)
                } else {
                    (&mut unknown, &mut n_unknown)
                };
                *n += 1;
                push_capped(
                    list,
                    json!({"row": row, "kind": kind, "object": object, "property": property, "reason": e}),
                );
                continue;
            }
        };
        let target = steps.last().map_or("model", |s| s.kind);
        if target != kind {
            n_invalid += 1;
            push_capped(
                &mut invalid,
                json!({"row": row, "kind": kind, "object": object, "property": property, "reason": format!("the object is a {target}")}),
            );
            continue;
        }
        if property == "display_folder" && !matches!(target, "column" | "measure" | "hierarchy") {
            n_invalid += 1;
            push_capped(
                &mut invalid,
                json!({"row": row, "kind": kind, "object": object, "property": property, "reason": format!("a {target} has no display folder")}),
            );
            continue;
        }
        let path: Vec<(&'static str, String)> = steps.iter().map(|s| (s.kind, s.name.clone())).collect();
        let object_name = full_name(m, &path);
        if let Some(at) = default_at {
            let file_default = get(at);
            let file_default = if format == "csv" {
                unguard(file_default)
            } else {
                file_default
            };
            let model_default = default_of(&defaults, &path, &property);
            if file_default != model_default && !is_cut_of(file_default, &model_default) {
                n_stale += 1;
                push_capped(
                    &mut stale,
                    json!({"row": row, "kind": kind, "object": object_name, "property": property, "file": file_default, "model": model_default}),
                );
            }
        }
        for (at, culture) in &columns {
            let raw = get(*at);
            let value = if format == "csv" { unguard(raw) } else { raw };
            if value.is_empty() {
                continue;
            }
            if value.chars().count() > MAX_TEXT_CHARS {
                n_invalid += 1;
                push_capped(
                    &mut invalid,
                    json!({"row": row, "kind": kind, "object": object_name, "property": property, "culture": culture, "reason": format!("longer than {MAX_TEXT_CHARS} characters")}),
                );
                continue;
            }
            let seen_key = format!(
                "{}\u{0}{}\u{0}{}",
                culture.to_ascii_lowercase(),
                object_key(&path),
                property
            );
            if let Some(first) = seen.insert(seen_key, row) {
                n_dup += 1;
                push_capped(
                    &mut duplicates,
                    json!({"row": row, "first_row": first, "kind": kind, "object": object_name, "property": property, "culture": culture}),
                );
            }
            let ci = match culture_index(&next, culture) {
                Some(ci) => ci,
                None => {
                    let list = next
                        .extra
                        .entry("cultures")
                        .or_insert_with(|| Value::Array(Vec::new()))
                        .as_array_mut()
                        .ok_or("the model's `cultures` is not an array")?;
                    list.push(json!({"name": culture}));
                    added.push(culture.clone());
                    list.len().saturating_sub(1)
                }
            };
            let old = before.get(&culture.to_ascii_lowercase()).and_then(|c| {
                let p: Vec<(&str, &str)> = path.iter().map(|(k, n)| (*k, n.as_str())).collect();
                c.get(&p, &property).map(str::to_string)
            });
            // the export cut it to what a cell holds: the whole text stays
            if old.as_deref().is_some_and(|old| is_cut_of(value, old)) {
                unchanged += 1;
            } else if set_translation(&mut next, ci, &steps, key, Some(value))? {
                changed += 1;
                push_capped(
                    &mut changes,
                    json!({"row": row, "culture": culture, "kind": kind, "object": object_name, "property": property, "before": old, "after": value}),
                );
            } else {
                unchanged += 1;
            }
        }
    }
    let mut result = json!({
        "preview": preview,
        "format": format,
        "rows": read,
        "cultures": columns.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>(),
        "cultures_added": added,
        "changed": changed,
        "unchanged": unchanged,
        "changes": changes,
        "unknown": unknown,
        "unknown_count": n_unknown,
        "stale": stale,
        "stale_count": n_stale,
        "invalid": invalid,
        "invalid_count": n_invalid,
        "duplicates": duplicates,
        "duplicate_count": n_dup,
        "ignored_columns": ignored,
    });
    let mut warnings = unknown_languages(&added);
    if !warnings.is_empty()
        && let Some(o) = result.as_object_mut()
    {
        o.insert("warnings".into(), json!(warnings));
    }
    if preview || (changed == 0 && added.is_empty()) {
        return Ok(result);
    }
    let out = apply(s, &json!({}), |m| {
        *m = next;
        Ok(Edit::new(json!({})))
    })?;
    if let (Some(w), Some(o)) = (
        out.get("warnings").and_then(Value::as_array),
        result.as_object_mut(),
    ) {
        warnings.extend(w.iter().filter_map(Value::as_str).map(str::to_string));
        o.insert("warnings".into(), json!(warnings));
    }
    Ok(result)
}

/// A case-insensitive key of an object path.
fn object_key(path: &[(&'static str, String)]) -> String {
    path.iter()
        .map(|(k, n)| format!("{k}:{}", n.to_lowercase()))
        .collect::<Vec<_>>()
        .join("\u{0}")
}
