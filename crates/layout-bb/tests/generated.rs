//! Generated reports written into an empty legacy layout and read back: the same report, the same
//! text; and what BIcraft does not know in a layout is still there after an edit
//! (`testsupport/gen_report.rs`).

#[path = "../../../testsupport/gen_report.rs"]
mod gen_report;
#[path = "../../../testsupport/gen_values.rs"]
mod gen_values;

use bicraft_layout::{read_layout, write_layout};
use bicraft_report::Report;
use gen_values::Rng;
use serde_json::{Value, json};

/// A layout without a page.
const EMPTY: &str = r#"{"config":"{}","layoutOptimization":0,"sections":[]}"#;

/// The generated report as one read from the empty layout and then edited.
fn written(report: &Report) -> Result<String, String> {
    let mut r = report.clone();
    let base = read_layout(EMPTY).map_err(|e| e.to_string())?;
    r.extra.extend(base.extra);
    write_layout(EMPTY, &r).map_err(|e| e.to_string())
}

#[test]
fn generated_reports_read_back_equal() {
    gen_report::run(300, gen_report::LEGACY, |report| {
        let text = written(report)?;
        let back = read_layout(&text).map_err(|e| e.to_string())?;
        gen_report::same(&gen_report::as_legacy(report), &gen_report::as_legacy(&back))?;
        // once read, the settings are in the order of the public schema
        let write = |r: &Report| write_layout(EMPTY, r).map_err(|e| e.to_string());
        let again = write(&back)?;
        if write(&read_layout(&again).map_err(|e| e.to_string())?)? != again {
            return Err("the report read back is written with another text".into());
        }
        Ok(())
    });
}

/// Puts a property of its own mark into objects of a layout, decoding the texts that hold JSON.
fn with_unknown(v: &mut Value, rng: &mut Rng, marks: &mut Vec<String>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m.iter_mut() {
                if ["config", "filters", "parameters"].contains(&k.as_str())
                    && let Some(mut inner) = x.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok())
                {
                    with_unknown(&mut inner, rng, marks);
                    *x = Value::String(inner.to_string());
                } else {
                    with_unknown(x, rng, marks);
                }
            }
            if rng.one_in(4) {
                let mark = format!("mark{}x", marks.len());
                m.insert("futureProperty".into(), json!({ &mark: [1, {"a": null}] }));
                marks.push(mark);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| with_unknown(x, rng, marks)),
        _ => {}
    }
}

#[test]
fn unknown_properties_of_generated_layouts_are_kept() {
    gen_report::run(200, gen_report::LEGACY, |report| {
        let mut layout: Value = serde_json::from_str(&written(report)?).unwrap();
        let mut marks = Vec::new();
        with_unknown(&mut layout, &mut Rng::new(1), &mut marks);
        let original = layout.to_string();
        let mut r = read_layout(&original).map_err(|e| e.to_string())?;
        if write_layout(&original, &r).map_err(|e| e.to_string())? != original {
            return Err("a layout no one edited is written with another text".into());
        }
        // an edit of every page and visual, so that none keeps its text
        for p in &mut r.pages {
            p.display_name.push('!');
            for v in &mut p.visuals {
                v.position.z += 1.0;
            }
        }
        let edited = write_layout(&original, &r).map_err(|e| e.to_string())?;
        if let Some(m) = marks.iter().find(|m| !edited.contains(m.as_str())) {
            let at = original.find(m.as_str()).unwrap_or(0);
            let before: String = original[..at].chars().rev().take(200).collect();
            let before: String = before.chars().rev().collect();
            return Err(format!("lost {m} after {before}"));
        }
        let back = read_layout(&edited).map_err(|e| e.to_string())?;
        gen_report::same(&gen_report::as_legacy(&r), &gen_report::as_legacy(&back))
    });
}
