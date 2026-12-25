//! Dev aid: measures that call one another down to a depth (G541), through everything that reads
//! them, each act with its time and its answer, on a thread with a small stack.
//!
//! ```text
//! cargo run --release -p bicraft-engine --example deep_bench -- KIND LEVELS [ACT…]
//! ```
//!
//! `KIND` is `every` or how a level reads the one or two below it (see [`level`]). The acts run on a
//! thread of `BICRAFT_BENCH_STACK` KiB (1024 by default: the main thread of a Windows program).
//! The numbers are indicative: they measure this machine in its current state.

use std::process::ExitCode;
use std::time::Instant;

use bicraft_engine::Session;
use serde_json::{Value, json};

const KINDS: [&str; 14] = [
    "straight",
    "two",
    "twice",
    "currency",
    "if",
    "vars",
    "function",
    "calculate",
    "calculate2",
    "all",
    "items",
    "sumx",
    "sumxall",
    "filter",
];

/// The expression of measure `i`.
fn level(kind: &str, i: usize) -> Option<String> {
    let (a, b, k) = (i.checked_sub(1)?, i.saturating_sub(2), i % 3 + 1);
    Some(match kind {
        "straight" => format!("[M{a}] + {i}"),
        "two" => format!("[M{a}] - [M{b}] + {i}"),
        "twice" => format!("[M{a}] / 2 + [M{a}] / 2"),
        "currency" => format!("[M{a}] * 1.0001 - [M{b}] / 3 + SUM(T[c])"),
        "if" => format!("IF([M{a}] > {i}, [M{a}] - {i}, [M{b}] + {i})"),
        "vars" => format!("VAR a = [M{a}] VAR b = [M{b}] RETURN a - b + {i}"),
        "function" => format!("Less([M{a}], [M{b}]) + {i}"),
        "calculate" => format!("CALCULATE([M{a}], T[k] = {k}) + {i}"),
        "calculate2" => {
            format!("CALCULATE([M{a}], T[k] = {k}) - CALCULATE([M{b}], T[k] <= {k}) + {i}")
        }
        "all" => format!("CALCULATE([M{a}], ALL(T[g])) - CALCULATE([M{b}], KEEPFILTERS(T[k] > {k})) + {i}"),
        "items" => format!("CALCULATE([M{a}], Items[Name] = \"Next\") - [M{b}] + {i}"),
        "sumx" => format!("SUMX(VALUES(T[g]), [M{a}]) - [M{b}] + {i}"),
        "sumxall" => format!("MAXX(ALL(T[g]), [M{a}]) - [M{b}] + {i}"),
        "filter" => format!("COUNTROWS(FILTER(ALL(T[g]), [M{a}] > {i})) + {i}"),
        _ => return None,
    })
}

fn model(kind: &str, levels: usize) -> Option<Value> {
    let first = if kind == "currency" {
        "SUM(T[c])"
    } else {
        "SUM(T[k])"
    };
    let mut measures = vec![json!({"name": "M0", "expression": first})];
    for i in 1..=levels {
        measures.push(json!({"name": format!("M{i}"), "expression": level(kind, i)?}));
    }
    let column = |name: &str, ty: &str| json!({"name": name, "dataType": ty, "sourceColumn": name, "summarizeBy": "none"});
    let rows: Vec<String> = (1..=12)
        .map(|k| format!("{{{k}, \"g{}\", {k}.0123}}", k % 3))
        .collect();
    let mut tables = vec![
        json!({"name": "T", "columns": [column("k", "int64"), column("g", "string"), column("c", "decimal")],
        "measures": measures,
        "partitions": [{"name": "T", "mode": "import", "source": {"type": "m",
            "expression": format!("#table({{\"k\", \"g\", \"c\"}}, {{{}}})", rows.join(", "))}}]}),
    ];
    if kind == "items" {
        tables.push(
            json!({"name": "Items", "calculationGroup": {"precedence": 1, "calculationItems":
            [{"name": "Next", "expression": "SELECTEDMEASURE() + 1"}]},
            "columns": [column("Name", "string")],
            "partitions": [{"name": "Items", "mode": "import", "source": {"type": "calculationGroup"}}]}),
        );
    }
    let functions = json!([{"name": "Less", "expression": "(x, y) => x - y"}]);
    Some(
        json!({"name": "Deep", "compatibilityLevel": 1702, "model": {"culture": "en-US",
        "discourageImplicitMeasures": true, "defaultPowerBIDataSourceVersion": "powerBI_V3",
        "tables": tables, "functions": functions}}),
    )
}

fn short(v: &Value) -> String {
    v.to_string().chars().take(260).collect()
}

fn act(s: &mut Session, name: &str, top: usize) -> Result<Value, String> {
    let rows = |v: Value| v["results"][0]["rows"].clone();
    Ok(match name {
        "row" => rows(s.execute(
            "dax.evaluate",
            &json!({"query": format!("EVALUATE ROW(\"x\", [M{top}])")}),
        )?),
        "groups" => rows(s.execute(
            "dax.evaluate",
            &json!({"query": format!("EVALUATE SUMMARIZECOLUMNS(T[g], \"x\", [M{top}]) ORDER BY T[g]")}),
        )?),
        "rows" => rows(s.execute(
            "dax.evaluate",
            &json!({"query": format!("EVALUATE ADDCOLUMNS(VALUES(T[k]), \"x\", [M{top}]) ORDER BY T[k]")}),
        )?),
        "visual" => {
            let snap = s.snapshot();
            let mut found = Vec::new();
            data(&snap, &mut found);
            Value::from(found)
        }
        "check" => s.execute(
            "dax.validate",
            &json!({"expression": format!("[M{top}] + 1"), "table": "T", "kind": "measure"}),
        )?["diagnostics"]
            .clone(),
        "query" => s.execute(
            "dax.validate_query",
            &json!({"query": format!("EVALUATE ROW(\"x\", [M{top}])")}),
        )?["diagnostics"]
            .clone(),
        "model" => s.execute("model.validate", &json!({}))?["valid"].clone(),
        "report" => s.execute("report.validate", &json!({}))?["valid"].clone(),
        "analyze" => s.execute("model.analyze", &json!({}))?["counts"].clone(),
        "lineage" => json!(
            s.execute("model.lineage", &json!({"measure": format!("M{top}")}))?
                .to_string()
                .len()
        ),
        "define" => json!(
            s.execute(
                "dax.define_query",
                &json!({"measure": format!("M{top}"), "references": true})
            )?
            .to_string()
            .len()
        ),
        "edit" => {
            s.execute(
                "measure.set",
                &json!({"table": "T", "name": "M1", "expression": "[M0] + 2"}),
            )?;
            json!("ok")
        }
        "cycle" => {
            // (kept: the model says it, and so does the evaluation)
            s.execute(
                "measure.set",
                &json!({"table": "T", "name": "M1", "expression": format!("[M{top}]")}),
            )?;
            let said = act(s, "row", top).err();
            json!([s.execute("model.validate", &json!({}))?["valid"], said])
        }
        other => return Err(format!("no act {other}")),
    })
}

/// The `data` of every visual of a snapshot.
fn data(v: &Value, out: &mut Vec<Value>) {
    match v {
        Value::Object(o) => {
            if let Some(rows) = o.get("rows").filter(|_| o.contains_key("columns")) {
                out.push(rows.clone());
            }
            if let Some(r) = o.get("unsupported").or_else(|| o.get("reason")) {
                out.push(r.clone());
            }
            o.values().for_each(|x| data(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| data(x, out)),
        _ => {}
    }
}

fn open(kind: &str, levels: usize) -> Result<Session, String> {
    let bim = model(kind, levels).ok_or("no such kind")?;
    let dir = bicraft_env::scratch::Scratch::new("deep-bench").map_err(|e| e.to_string())?;
    let path = dir.path().join("model.bim");
    std::fs::write(&path, bim.to_string()).map_err(|e| e.to_string())?;
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path}))?;
    s.execute("report.new", &json!({"pages": ["P"]}))?;
    s.execute(
        "visual.add",
        &json!({"page": "P", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
            "fields": [{"role": "Values", "field": "T[g]"}, {"role": "Values", "field": format!("[M{levels}]")}]}),
    )?;
    Ok(s)
}

const ACTS: [&str; 14] = [
    "row", "groups", "rows", "visual", "check", "query", "model", "report", "analyze", "lineage", "define",
    "cycle", "edit", "row",
];

fn run(kind: &str, levels: usize, acts: &[String]) -> Result<(), String> {
    let t = Instant::now();
    let mut s = open(kind, levels)?;
    println!(
        "{kind:10} {levels:5} {:8} {:9.1} ms",
        "open",
        t.elapsed().as_secs_f64() * 1e3
    );
    for a in acts {
        let t = Instant::now();
        let r = act(&mut s, a, levels);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let said = match &r {
            Ok(v) => short(v),
            Err(e) => format!("ERROR {}", e.chars().take(260).collect::<String>()),
        };
        println!("{kind:10} {levels:5} {a:8} {ms:9.1} ms  {said}");
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [kind, levels, acts @ ..] = args.as_slice() else {
        eprintln!("usage: deep_bench KIND|every LEVELS [ACT…]");
        return ExitCode::from(2);
    };
    let Ok(levels) = levels.parse::<usize>() else {
        eprintln!("LEVELS is a number");
        return ExitCode::from(2);
    };
    let kinds: Vec<String> = match kind.as_str() {
        "every" => KINDS.iter().map(ToString::to_string).collect(),
        k => vec![k.to_string()],
    };
    let acts: Vec<String> = match acts {
        [] => ACTS.iter().map(ToString::to_string).collect(),
        some => some.to_vec(),
    };
    let stack: usize = std::env::var("BICRAFT_BENCH_STACK")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1024);
    let work = std::thread::Builder::new()
        .stack_size(stack.saturating_mul(1024))
        .spawn(move || {
            for k in &kinds {
                if let Err(e) = run(k, levels, &acts) {
                    println!("{k:10} {levels:5} ERROR {e}");
                }
            }
        });
    match work.map(std::thread::JoinHandle::join) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        _ => ExitCode::FAILURE,
    }
}
