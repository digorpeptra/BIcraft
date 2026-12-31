//! Measures analysts write every day against the answers another engine gives to the same questions
//! asked in SQL (`tests/everyday`, made by `oracles/everyday-measures`; docs/dev/dax-oracle.md,
//! "Everyday measures"). The other random comparisons check BIcraft against itself.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

/// Every question of a model, asked twice: as a visual asks it (`SUMMARIZECOLUMNS` with subtotals,
/// which leaves out the rows without a value), then row by row over the members, where blanks show.
fn check(name: &str, bim: &str, answers: &str) {
    let dir = TempDir::new("engine-everyday");
    let path = dir.path().join(format!("{name}.bim"));
    std::fs::write(&path, bim).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let pbix = dir.path().join(format!("{name}.pbix"));
    s.execute("file.save_as", &json!({"path": pbix})).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": pbix})).unwrap();

    let doc: Value = serde_json::from_str(answers).unwrap();
    let only = std::env::var("BICRAFT_EVERYDAY").ok();
    let questions = doc["questions"].as_array().unwrap();
    let mut wrong = Vec::new();
    for q in questions {
        let id = q["id"].as_str().unwrap();
        if only.as_deref().is_some_and(|o| o != id) {
            continue;
        }
        if let Err(e) = as_a_visual(&mut s, q) {
            wrong.push(format!("{name}/{id} as a visual: {e}"));
        }
        if q["alone"] == true
            && let Err(e) = row_by_row(&mut s, q)
        {
            wrong.push(format!("{name}/{id} row by row: {e}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} answers of {} questions differ:\n{}",
        wrong.len(),
        questions.len(),
        wrong.join("\n")
    );
}

fn texts(v: &Value) -> Vec<&str> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect()
}

/// The slicers as filter tables: `TREATAS({2024}, 'Date'[Year])`.
fn slicers(q: &Value) -> Vec<String> {
    let literal = |v: &Value| v.to_string();
    q["slicer"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| {
            let members: Vec<String> = x[1].as_array().unwrap().iter().map(literal).collect();
            format!("TREATAS({{{}}}, {})", members.join(", "), x[0].as_str().unwrap())
        })
        .collect()
}

fn rows(s: &mut Session, query: &str) -> Result<Vec<Vec<Value>>, String> {
    let v = s
        .execute("dax.evaluate", &json!({"query": query, "max_rows": 100_000}))
        .map_err(|e| format!("refused: {e}"))?;
    let r = &v["results"][0];
    let names: Vec<&str> = r["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    let cells = |row: &Value| names.iter().map(|n| row[*n].clone()).collect();
    Ok(r["rows"].as_array().unwrap().iter().map(cells).collect())
}

pub(crate) fn as_a_visual(s: &mut Session, q: &Value) -> Result<(), String> {
    let by = texts(&q["by"]);
    let levels: Vec<String> = by
        .iter()
        .enumerate()
        .map(|(i, c)| format!("{c}, \"t{i}\""))
        .collect();
    let mut args = vec![format!("ROLLUPADDISSUBTOTAL({})", levels.join(", "))];
    args.extend(slicers(q));
    let query = format!(
        "DEFINE MEASURE {}[Asked] = {} EVALUATE SUMMARIZECOLUMNS({}, \"v\", [Asked])",
        home(&by),
        q["dax"].as_str().unwrap(),
        args.join(", ")
    );
    // columns: the members, a "subtotal" flag for each, the value
    let n = by.len();
    let got = rows(s, &query)?
        .into_iter()
        .map(|r| {
            let level = r[n..2 * n].iter().filter(|t| **t == false).count();
            let mut row = vec![json!(level)];
            row.extend_from_slice(&r[..level]);
            row.push(r[2 * n].clone());
            row
        })
        .collect();
    let expected = q["rows"].as_array().unwrap().iter();
    let expected = expected.map(|r| r.as_array().unwrap().clone());
    differences(got, expected.filter(|r| !r[r.len() - 1].is_null()).collect())
}

/// The table the measure of a query is defined on: any table does.
fn home(by: &[&str]) -> String {
    by[0].split('[').next().unwrap().to_string()
}

pub(crate) fn row_by_row(s: &mut Session, q: &Value) -> Result<(), String> {
    let by = texts(&q["by"]);
    // the columns of one table give the members that go together, those of others are crossed
    let mut tables: Vec<(String, Vec<&str>)> = Vec::new();
    for c in &by {
        let t = home(&[c]);
        match tables.iter_mut().find(|(x, _)| *x == t) {
            Some((_, cs)) => cs.push(c),
            None => tables.push((t, vec![c])),
        }
    }
    let mut members: Vec<String> = tables
        .iter()
        .map(|(t, cs)| match cs[..] {
            [c] => format!("VALUES({c})"),
            _ => format!("SUMMARIZE(VALUES({t}), {})", cs.join(", ")),
        })
        .collect();
    let crossed = match members.len() {
        1 => members.remove(0),
        _ => format!("CROSSJOIN({})", members.join(", ")),
    };
    let columns: Vec<String> = by
        .iter()
        .enumerate()
        .map(|(i, c)| format!("\"k{i}\", {c}"))
        .collect();
    let mut table = format!(
        "SELECTCOLUMNS(ADDCOLUMNS({crossed}, \"v\", [Asked]), {}, \"x\", [v])",
        columns.join(", ")
    );
    let filters = slicers(q);
    let mut total = "[Asked]".to_string();
    if !filters.is_empty() {
        table = format!("CALCULATETABLE({table}, {})", filters.join(", "));
        total = format!("CALCULATE([Asked], {})", filters.join(", "));
    }
    let define = format!(
        "DEFINE MEASURE {}[Asked] = {}",
        home(&by),
        q["dax"].as_str().unwrap()
    );
    let level = |n: usize| {
        let rows = q["rows"].as_array().unwrap().iter();
        rows.map(|r| r.as_array().unwrap().clone())
            .filter(|r| r[0] == n)
            .collect::<Vec<_>>()
    };
    let with_level = |n: usize, rows: Vec<Vec<Value>>| {
        let row = |mut r: Vec<Value>| {
            r.insert(0, json!(n));
            r
        };
        rows.into_iter().map(row).collect()
    };
    let got = rows(s, &format!("{define} EVALUATE ROW(\"x\", {total})"))?;
    differences(with_level(0, got), level(0)).map_err(|e| format!("total: {e}"))?;
    let got = rows(s, &format!("{define} EVALUATE {table}"))?;
    differences(with_level(by.len(), got), level(by.len()))
}

/// Both sides have the same cells with the same values, in any order. Numbers agree to nine digits:
/// the two engines do not add in the same order.
pub(crate) fn differences(mut got: Vec<Vec<Value>>, mut expected: Vec<Vec<Value>>) -> Result<(), String> {
    let member = |v: &Value| v.as_f64().map_or_else(|| v.to_string(), |x| x.to_string());
    let key = |r: &Vec<Value>| r[..r.len() - 1].iter().map(member).collect::<Vec<_>>();
    got.sort_by_key(key);
    expected.sort_by_key(key);
    let show = |r: &Vec<Value>| serde_json::to_string(r).unwrap();
    let mut out = Vec::new();
    let (mut g, mut e) = (got.iter().peekable(), expected.iter().peekable());
    loop {
        match (g.peek(), e.peek()) {
            (None, None) => break,
            (Some(a), Some(b)) if key(a) == key(b) => {
                if !same(&a[a.len() - 1], &b[b.len() - 1]) {
                    out.push(format!("{} for {}", show(a), show(b)));
                }
                g.next();
                e.next();
            }
            (Some(a), b) if b.is_none_or(|b| key(a) < key(b)) => {
                out.push(format!("{} not expected", show(a)));
                g.next();
            }
            (_, b) => {
                out.extend(b.map(|b| format!("{} missing", show(b))));
                e.next();
            }
        }
    }
    match out.len() {
        0 => Ok(()),
        n => Err(format!(
            "{n} of {} cells: {}",
            expected.len(),
            out[..n.min(4)].join(", ")
        )),
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0),
        _ => a == b,
    }
}

#[test]
fn a_shop_as_another_engine_answers() {
    check(
        "sales",
        include_str!("../everyday/sales.bim"),
        include_str!("../everyday/sales.json"),
    );
}

#[test]
fn a_hospital_as_another_engine_answers() {
    check(
        "hospital",
        include_str!("../everyday/hospital.bim"),
        include_str!("../everyday/hospital.json"),
    );
}

#[test]
fn machines_as_another_engine_answers() {
    check(
        "sensors",
        include_str!("../everyday/sensors.bim"),
        include_str!("../everyday/sensors.json"),
    );
}
