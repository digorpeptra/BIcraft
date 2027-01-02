//! `query.export`: every row of a Power Query (M) query, or of the query at one of its applied
//! steps, written to a CSV file, as the Power Query editor's Home › Output data exports the
//! query's results (seen in Power BI Desktop 2.159.1231.0). The query is evaluated as
//! `query.preview` evaluates it (`query_preview::evaluate`), without a row limit beyond the
//! evaluator's; nothing in the model changes.
//!
//! The CSV is written as `visual.export_data` writes it: UTF-8 with a byte order mark, a header
//! row, CRLF line ends, an empty text quoted, a text or a column's name that starts with `=`, `+`,
//! `-` or `@` prefixed with `'`.

use std::path::PathBuf;

use bicraft_locale::cellformat::unrun;
use serde_json::{Value, json};

use crate::Session;
use crate::export_data::{Col, csv_field, csv_text, write_file};
use crate::params::{allow, str_param};

/// Largest file written, in bytes.
const MAX_BYTES: usize = 1 << 30;
/// Most columns with errors named in the answer.
const MAX_NAMED: usize = 20;

/// `query.export {name? | expression?, partition?, step?, queries?, data_root?,
/// allow_connectors?, timeout_ms?, out}`.
pub(crate) fn query_export(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "step",
            "queries",
            "data_root",
            "allow_connectors",
            "timeout_ms",
            "out",
        ],
    )?;
    let out = str_param(p, "out")?.trim();
    if out.is_empty() || !out.to_ascii_lowercase().ends_with(".csv") {
        return Err("`out` must be the .csv file to write".into());
    }
    let ev = crate::query_preview::evaluate(s, p, None, true)?;
    let cols = ev.data.columns();
    let heads: Vec<Col> = cols
        .iter()
        .map(|c| Col::of(&json!({"name": c.name, "data_type": c.data_type.as_tmsl().unwrap_or("")})))
        .collect();
    let rows = cols.first().map_or(0, |c| c.values.len());
    let mut text = String::from("\u{feff}");
    for (i, c) in heads.iter().enumerate() {
        if i > 0 {
            text.push(',');
        }
        csv_field(&mut text, &unrun(&c.name));
    }
    text.push_str("\r\n");
    for r in 0..rows {
        for (i, h) in heads.iter().enumerate() {
            if i > 0 {
                text.push(',');
            }
            let v = crate::query_preview::shown_cell(&ev.data, i, r);
            if v.as_str() == Some("") {
                // an empty text, unlike a blank, is written quoted
                text.push_str("\"\"");
            } else {
                csv_field(&mut text, &csv_text(&v, h));
            }
        }
        text.push_str("\r\n");
        if text.len() > MAX_BYTES {
            return Err(format!("the CSV would be larger than {} MB", MAX_BYTES >> 20));
        }
    }
    let path = PathBuf::from(out);
    write_file(&path, text.as_bytes())?;
    // what the file lacks: rows a service left out, and the cells in error, which have no value to write
    let failed = ev.errors.iter().zip(cols).filter(|(n, _)| **n > 0);
    let mut warnings = ev.cuts.clone();
    warnings.extend(failed.take(MAX_NAMED).map(|(n, c)| {
        format!(
            "{n} error(s) of the column `{}` are written as empty cells",
            c.name
        )
    }));
    let mut said = json!({
        "name": ev.name,
        "step": ev.step,
        "source": ev.kind,
        "path": path.display().to_string(),
        "bytes": text.len(),
        "columns": cols.iter().map(|c| c.name.clone()).collect::<Vec<_>>(),
        "rows": rows,
        "elapsed_ms": u64::try_from(ev.started.elapsed().as_millis()).unwrap_or(u64::MAX),
    });
    if !warnings.is_empty() {
        said["warnings"] = json!(warnings);
    }
    Ok(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_every_row_of_the_query_or_of_a_step() {
        let dir = crate::tempdir::TempDir::new("query-export");
        let mut s = Session::new();
        s.execute("model.new", &json!({"name": "Shop"})).unwrap();
        let m = "let\n    Source = #table(type table [Product = text, Qty = Int64.Type], {{\"Bike\", 2}, {\"=Car, red\", 1}, {\"Pen\", null}}),\n    Kept = Table.SelectRows(Source, each [Qty] <> 1)\nin\n    Kept";
        s.execute("table.import", &json!({"name": "Sales", "m": m}))
            .unwrap();
        let out = dir.join("sales.csv");
        let v = s
            .execute(
                "query.export",
                &json!({"name": "Sales", "out": out.display().to_string()}),
            )
            .unwrap();
        assert_eq!(v["rows"], 2);
        let text = std::fs::read_to_string(&out).unwrap();
        assert_eq!(text, "\u{feff}Product,Qty\r\nBike,2\r\nPen,\r\n");
        // the query at its first step, text quoted and guarded
        let v = s
            .execute(
                "query.export",
                &json!({"name": "Sales", "step": "Source", "out": out.display().to_string()}),
            )
            .unwrap();
        assert_eq!(v["rows"], 3);
        let text = std::fs::read_to_string(&out).unwrap();
        assert!(text.contains("\r\n\"'=Car, red\",1\r\n"), "{text}");
        // a column's name is guarded too, and an empty text is not a blank
        let m = "#table(type table [#\"=A\" = text], {{\"\"}, {null}})";
        let params = json!({"expression": m, "out": out.display().to_string()});
        s.execute("query.export", &params).unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        assert_eq!(text, "\u{feff}'=A\r\n\"\"\r\n\r\n");
        // a cell in error is not taken for one without a value
        assert_eq!(v.get("warnings"), None);
        let m = "#table(type table [A = number], {{1}, {error \"no\"}, {null}})";
        let params = json!({"expression": m, "out": out.display().to_string()});
        let v = s.execute("query.export", &params).unwrap();
        let said = v["warnings"].as_array().unwrap();
        assert!(
            said.len() == 1
                && said[0]
                    .as_str()
                    .unwrap()
                    .starts_with("1 error(s) of the column `A`"),
            "{v}"
        );
        for bad in [
            json!({"name": "Sales"}),
            json!({"name": "Sales", "out": "a.txt"}),
            json!({"name": "Sales", "out": 5}),
            json!({"name": "Nope", "out": "a.csv"}),
            json!({"expression": "1 +", "out": "a.csv"}),
            json!({"name": "Sales", "out": "a.csv", "x": 1}),
        ] {
            assert!(s.execute("query.export", &bad).is_err(), "{bad}");
        }
    }
}
