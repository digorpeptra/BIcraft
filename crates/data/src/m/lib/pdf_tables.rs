//! `Pdf.Tables`: a PDF file's pages as a navigation table, each page's text in rows and columns,
//! then the tables found inside pages (`Kind` "Table"; `crate::pdf`; `docs/formats/pdf.md`).
//!
//! Role: convert pdf table

use std::rc::Rc;
use std::time::Instant;

use super::misc::binary;
use super::table::{col, make};
use super::{Builtin, arg, b, conv_err};
use crate::m::eval::Interp;
use crate::m::value::{Flow, Kind, MType, Res, Value, err, expr_err, fatal, unsupported};
use crate::pdf::{self, Caps, PdfError};

pub(crate) static FUNCS: &[Builtin] = &[b("Pdf.Tables", 1, 2, pdf_tables)];

fn pdf_err<T>(e: PdfError) -> Res<T> {
    match e {
        PdfError::Limit(m) => fatal(crate::Error::LimitExceeded(m)),
        PdfError::Unsupported(m) => unsupported(format!("PDF files: {m}")),
        e @ PdfError::Malformed(_) => err("DataFormat.Error", format!("The file is {e}.")),
    }
}

/// A page option: a whole number from 1.
fn page_option(name: &str, v: &Value) -> Res<Option<usize>> {
    match v {
        Value::Null => Ok(None),
        Value::Number(n) => {
            let f = n.f();
            if f.fract() == 0.0 && f >= 1.0 {
                Ok(Some(if f >= usize::MAX as f64 {
                    usize::MAX
                } else {
                    f as usize
                }))
            } else {
                expr_err(format!(
                    "The option {name} must be a whole number from 1, not {f}."
                ))
            }
        }
        other => conv_err(other, "Number"),
    }
}

/// The options BIcraft honours: what `crate::pdf` reads, and whether tables that continue on the
/// next page are joined (`MultiPageTables`, true by default).
type Options = (pdf::Options, bool);

/// `StartPage`, `EndPage`, `MultiPageTables`, `EnforceBorderLines` and `Implementation = "1.3"`;
/// any other option that is set is refused with its reason.
fn options(v: &Value) -> Res<Options> {
    let mut o = pdf::Options::default();
    let mut multi = true;
    let r = match v {
        Value::Null => return Ok((o, multi)),
        Value::Record(r) => r,
        other => return conv_err(other, "Record"),
    };
    for (name, value) in r.names.iter().zip(&r.values) {
        match (&**name, value) {
            ("StartPage", _) => o.first = page_option(name, value)?.unwrap_or(1),
            ("EndPage", _) => o.last = page_option(name, value)?,
            (_, Value::Null) => {}
            ("MultiPageTables", Value::Logical(m)) => multi = *m,
            ("EnforceBorderLines", Value::Logical(e)) => o.enforce_border_lines = *e,
            // the version Desktop's navigator writes: BIcraft's own detection stands in for it
            // (its tables are not compared with Desktop's, docs/formats/pdf.md)
            ("Implementation", Value::Text(t)) if &**t == "1.3" => {}
            ("Implementation", Value::Text(t)) if matches!(&**t, "1.1" | "1.2") => {
                return unsupported(format!(
                    "`Pdf.Tables` option `Implementation = \"{t}\"`: that older table detection of \
                     Power Query is not available; BIcraft has one of its own, which stands in for \
                     version 1.3"
                ));
            }
            ("Implementation", Value::Text(t)) => {
                return expr_err(format!(
                    "The option Implementation must be \"1.3\", \"1.2\", \"1.1\" or null, not \"{t}\"."
                ));
            }
            ("Implementation", other) => return conv_err(other, "Text"),
            ("MultiPageTables" | "EnforceBorderLines", other) => return conv_err(other, "Logical"),
            _ => return unsupported(format!("`Pdf.Tables` option `{name}`")),
        }
    }
    if o.last.is_some_and(|e| e < o.first) {
        return expr_err(format!(
            "The EndPage option is before the StartPage option ({}).",
            o.first
        ));
    }
    Ok((o, multi))
}

fn caps(interp: &Interp) -> Caps {
    let limits = &interp.limits;
    let left = interp.time_left();
    Caps {
        max_stream_bytes: limits.max_bytes,
        max_total_bytes: limits.max_bytes.saturating_mul(4),
        max_glyphs: limits.max_cell_bytes,
        deadline: left.and_then(|d| Instant::now().checked_add(d)),
        ..Caps::default()
    }
}

/// `Pdf.Tables(pdf, options)`: a row per page (`Id` and `Name` `Page001`…, `Kind` "Page"),
/// `Data` the page's text as a table of text columns `Column1`…, or an error saying why the
/// page's text is not read; then a row per table found (`Table001`…, `Kind` "Table").
fn pdf_tables(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if !matches!(arg(a, 0), Value::Binary(_)) {
        return conv_err(arg(a, 0), "Binary");
    }
    let (options, multi) = options(arg(a, 1))?;
    let bytes = binary(arg(a, 0))?;
    interp.tick((bytes.len() / 64) as u64)?;
    let pages = match pdf::pages(&bytes, &caps(interp), &options) {
        Ok(p) => p,
        Err(e) => return pdf_err(e),
    };
    let found = pdf::tables(&pages, multi);
    let mut rows = Vec::with_capacity(pages.len().saturating_add(found.len()));
    for page in pages {
        let id = Value::text(format!("Page{:03}", page.number));
        let data = match page.rows {
            Ok(cells) => page_table(interp, cells)?,
            Err(why) => match err::<Value>("DataFormat.Error", why) {
                Err(Flow::Err(e)) => Value::Error(e),
                Err(f) => return Err(f),
                Ok(v) => v,
            },
        };
        rows.push(vec![id.clone(), id, Value::text("Page"), data]);
    }
    for (i, table) in found.into_iter().enumerate() {
        let id = Value::text(format!("Table{:03}", i + 1));
        let data = page_table(interp, table.rows)?;
        rows.push(vec![id.clone(), id, Value::text("Table"), data]);
    }
    make(
        interp,
        vec![
            col("Id", MType::prim(Kind::Text)),
            col("Name", MType::prim(Kind::Text)),
            col("Kind", MType::prim(Kind::Text)),
            col("Data", MType::prim(Kind::Table)),
        ],
        rows,
    )
}

fn page_table(interp: &mut Interp, cells: Vec<Vec<Option<String>>>) -> Res<Value> {
    let width = cells.first().map_or(0, Vec::len);
    interp.tick((cells.len() as u64).saturating_mul(width as u64))?;
    let columns = (1..=width)
        .map(|i| {
            col(
                Rc::<str>::from(format!("Column{i}")),
                MType::prim(Kind::Text).nullable(),
            )
        })
        .collect();
    let rows = cells
        .into_iter()
        .map(|r| {
            r.into_iter()
                .map(|c| c.map_or(Value::Null, Value::text))
                .collect()
        })
        .collect();
    make(interp, columns, rows)
}
