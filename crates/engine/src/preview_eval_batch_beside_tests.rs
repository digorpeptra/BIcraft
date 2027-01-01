//! The questions of a suite of tests answered by the judge too, beside the plan's answers: with `BICRAFT_BESIDE=FILE`,
//! what differs is written to that file, one JSON line each (`docs/dev/engine.md`, "Random comparisons").
//!
//! `BICRAFT_BESIDE=/tmp/beside.jsonl cargo test -p bicraft-engine --lib`: tests that count what is read may fail then, as each
//! question is asked again.

use serde_json::{Value, json};

use super::super::{asked_of, storage_engine};
use crate::Session;

/// Whether two values are the same, up to the last digits of a sum in another order.
fn alike(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len() && a.iter().all(|(k, x)| b.get(k).is_some_and(|y| alike(x, y)))
        }
        _ => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => x == y || (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
            _ => a == b,
        },
    }
}

/// Whether two answers hold the same rows, in the same order where the question gives one.
fn same(a: &Value, b: &Value, ordered: bool) -> bool {
    let tables = |v: &Value| v["results"].as_array().cloned().unwrap_or_default();
    let (a, b) = (tables(a), tables(b));
    a.len() == b.len()
        && a.iter().zip(&b).all(|(a, b)| {
            let rows = |t: &Value| {
                let mut rows = t["rows"].as_array().cloned().unwrap_or_default();
                if !ordered {
                    rows.sort_by_cached_key(Value::to_string);
                }
                rows
            };
            let (x, y) = (rows(a), rows(b));
            a["columns"] == b["columns"] && x.len() == y.len() && x.iter().zip(&y).all(|(x, y)| alike(x, y))
        })
}

/// Asks the question `p` of the judge too and writes what differs from `answered`.
pub(in crate::preview) fn beside(s: &Session, p: &Value, answered: &Result<Value, String>) {
    let Some(file) = std::env::var_os("BICRAFT_BESIDE") else {
        return;
    };
    if !storage_engine() {
        return;
    }
    let judge = asked_of(false, || super::super::query::dax_evaluate(s, p));
    let text = p["query"].as_str().unwrap_or_default();
    let ordered = text.to_uppercase().contains("ORDER BY");
    let kind = match (answered, &judge) {
        (Ok(a), Ok(b)) if same(a, b, ordered) => return,
        (Ok(a), Ok(b)) if same(a, b, false) => "order",
        (Err(a), Err(b)) if a == b => return,
        (Err(_), Err(_)) => "message",
        _ => "value",
    };
    let short = |r: &Result<Value, String>| match r {
        Ok(v) => v["results"].to_string().chars().take(1500).collect(),
        Err(e) => format!("error: {e}"),
    };
    let line = json!({"kind": kind, "test": std::thread::current().name(), "query": text,
        "plan": short(answered), "judge": short(&judge)});
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}
