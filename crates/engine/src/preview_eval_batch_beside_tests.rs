//! The questions of a suite of tests answered by the plan too, beside the evaluator's answers: with `BICRAFT_BESIDE=FILE`,
//! what differs or is left to the evaluator is written to that file, one JSON line each (`docs/dev/engine.md`,
//! "Random comparisons").
//!
//! `BICRAFT_BESIDE=/tmp/beside.jsonl cargo test -p bicraft-engine --lib`: tests that count what is read may fail then, as each
//! question is asked again. With `BICRAFT_SLOWER=FILE`, those that take the plan over 1.5 times as long, and over 5 ms.

use serde_json::{Value, json};

use super::super::{set_storage_engine, storage_engine};
use super::{OFF, ON};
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

/// Asks the question `p` of the plan too and writes what differs from `answered`.
pub(in crate::preview) fn beside(s: &Session, p: &Value, answered: &Result<Value, String>) {
    let Some(file) = std::env::var_os("BICRAFT_BESIDE") else {
        return;
    };
    if ON.with(std::cell::Cell::get) || !storage_engine() {
        return;
    }
    let off = OFF.with(|o| o.replace(false));
    let (plan, left) = super::by_plan(|| super::super::query::dax_evaluate(s, p));
    OFF.with(|o| o.set(off));
    let text = p["query"].as_str().unwrap_or_default();
    let ordered = text.to_uppercase().contains("ORDER BY");
    let kind = match (&plan, answered) {
        _ if left.is_some() => "left",
        (Ok(a), Ok(b)) if same(a, b, ordered) => return,
        (Ok(a), Ok(b)) if same(a, b, false) => "order",
        (Err(a), Err(b)) if a == b => return,
        (Err(_), Err(_)) => "message",
        _ => "value",
    };
    set_storage_engine(false);
    OFF.with(|o| o.set(true));
    let general = super::super::query::dax_evaluate(s, p);
    OFF.with(|o| o.set(off));
    set_storage_engine(true);
    let short = |r: &Result<Value, String>| match r {
        Ok(v) => v["results"].to_string().chars().take(1500).collect(),
        Err(e) => format!("error: {e}"),
    };
    let line = json!({"kind": kind, "test": std::thread::current().name(), "query": text, "left": left,
        "plan": short(&plan), "present": short(answered), "general": short(&general)});
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}

/// Asks the question `p` of the evaluator and of the plan by turns, nothing kept between two, and writes what takes the plan
/// longer: the least of three each.
pub(in crate::preview) fn slower(s: &Session, p: &Value) {
    let Some(file) = std::env::var_os("BICRAFT_SLOWER") else {
        return;
    };
    // (what is timed of the evaluator comes back here)
    if ON.with(std::cell::Cell::get) || OFF.with(std::cell::Cell::get) || !storage_engine() {
        return;
    }
    let timed = |plan: bool| {
        super::super::super::emptied(s);
        let from = std::time::Instant::now();
        let r = match plan {
            true => super::by_plan(|| super::super::query::dax_evaluate(s, p)).0,
            false => super::super::query::dax_evaluate(s, p),
        };
        (from.elapsed().as_secs_f64() * 1e3, r.is_ok())
    };
    let (mut plan, mut present) = (f64::MAX, f64::MAX);
    for turn in 0..3 {
        let (took, right) = timed(true);
        plan = plan.min(took);
        if !right || turn == 0 && plan < 5.0 {
            break;
        }
        OFF.with(|o| o.set(true));
        present = present.min(timed(false).0);
        OFF.with(|o| o.set(false));
        if plan < 1.5 * present {
            break;
        }
    }
    super::super::super::emptied(s);
    if plan < 5.0 || present == f64::MAX || plan < 1.5 * present {
        return;
    }
    let line =
        json!({"test": std::thread::current().name(), "query": p["query"], "plan": plan, "present": present});
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = f.write_all(format!("{line}\n").as_bytes());
    }
}
