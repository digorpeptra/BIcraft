//! What pages show, against SQL (docs/dev/page-sql.md): visuals drawn from a seed over three synthetic
//! models (a retailer, a hospital, a network of sensors), their values and orders worked out by
//! `oracles/page-sql/pages.py` with SQLite from what each visual means, and stored here as our own data
//! (`tests/page_sql/cases.json`). `BICRAFT_PAGE_SQL` names a file of other cases.

use std::collections::HashMap;

use bicraft_engine::Session;
use serde_json::{Value, json};

/// The placeholders of `v` (`$p`, `$v`…) replaced by the names the session gave.
fn named(v: &Value, names: &HashMap<String, String>) -> Value {
    match v {
        Value::String(s) => match s.strip_prefix('$').and_then(|k| names.get(k)) {
            Some(n) => json!(n),
            None => v.clone(),
        },
        Value::Array(a) => a.iter().map(|x| named(x, names)).collect(),
        Value::Object(o) => o.iter().map(|(k, x)| (k.clone(), named(x, names))).collect(),
        _ => v.clone(),
    }
}

/// The columns `step` names ("$s:[Revenue]": of the visual `$s`) replaced by their places in its data, which a
/// click gives.
fn placed(s: &Session, page: &str, step: &Value, names: &HashMap<String, String>) -> Result<Value, String> {
    let at = |v: &Value| -> Result<Value, String> {
        let Some((visual, field)) = v.as_str().and_then(|v| v.strip_prefix('$')?.split_once(':')) else {
            return Ok(v.clone());
        };
        let data = shown(s, page, names.get(visual).map_or("", String::as_str));
        Ok(json!(columns(&json!([field]), &data["data"]["columns"])?[0]))
    };
    let mut step = named(step, names);
    if !step["measure"].is_null() {
        step["measure"] = at(&step["measure"])?;
    }
    let point = step.get_mut("point").and_then(Value::as_array_mut);
    for p in point.into_iter().flatten() {
        p["c"] = at(&p["c"])?;
    }
    Ok(step)
}

/// `v` of a page of the snapshot, once its data is there.
fn shown(s: &Session, page: &str, visual: &str) -> Value {
    for _ in 0..100 {
        let snap = s.snapshot();
        let pages = snap["report"]["pages"].as_array().cloned().unwrap_or_default();
        let found = pages
            .iter()
            .filter(|p| p["name"] == page)
            .flat_map(|p| p["visuals"].as_array().into_iter().flatten())
            .find(|v| v["name"] == visual)
            .cloned()
            .unwrap_or_default();
        if !found["data"].is_null() {
            return found;
        }
    }
    panic!("no data for {visual}")
}

/// The days of a date the snapshot writes with its time.
fn day(v: &Value) -> Value {
    match v.as_str().and_then(|s| s.strip_suffix("T00:00:00")) {
        Some(d) => json!(d),
        None => v.clone(),
    }
}

/// Sums of real numbers differ in their last digits with the order of the additions.
fn same(want: &Value, got: &Value, size: f64) -> bool {
    match (want.as_f64(), got.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() <= 1e-9 * a.abs().max(b.abs()) + 1e-12 * size,
        _ => *want == day(got),
    }
}

fn rows_of(v: &Value) -> Vec<Vec<Value>> {
    let rows = v.as_array().into_iter().flatten();
    rows.map(|r| r.as_array().cloned().unwrap_or_default()).collect()
}

/// The largest number of some rows.
fn size(rows: &[Vec<Value>]) -> f64 {
    let all = rows.iter().flatten().filter_map(Value::as_f64);
    all.fold(1.0, |a, x| a.max(x.abs()))
}

/// The first difference between two lists of rows.
fn apart(what: &str, want: &[Vec<Value>], got: &[Vec<Value>]) -> Result<(), String> {
    let size = size(want);
    let equal =
        |a: &[Value], b: &[Value]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b, size));
    if let Some(i) = (0..want.len().max(got.len())).find(|i| match (want.get(*i), got.get(*i)) {
        (Some(a), Some(b)) => !equal(a, b),
        _ => true,
    }) {
        let one = |x: Option<&Vec<Value>>| x.map_or("nothing".into(), |r| json!(r).to_string());
        return Err(format!(
            "{what}, row {i} of {} ({} given): SQL {}, page {}",
            want.len(),
            got.len(),
            one(want.get(i)),
            one(got.get(i))
        ));
    }
    Ok(())
}

/// The rows `[member, step, value]` added up by member.
fn added(rows: &[Vec<Value>]) -> Vec<Vec<Value>> {
    let mut out: Vec<Vec<Value>> = Vec::new();
    for r in rows {
        let (member, x) = (&r[0], r[2].as_f64().unwrap_or(0.0));
        match out.iter_mut().find(|o| o[0] == *member) {
            Some(o) => o[1] = json!(o[1].as_f64().unwrap_or(0.0) + x),
            None => out.push(vec![member.clone(), json!(x)]),
        }
    }
    out
}

/// Rows without their order: by the texts of their first `keys` cells.
fn unordered(mut rows: Vec<Vec<Value>>, keys: usize) -> Vec<Vec<Value>> {
    rows.sort_by_cached_key(|r| {
        let k: Vec<Value> = r.iter().take(keys).map(day).collect();
        // 1 and 1.0 are one number
        json!(
            k.iter()
                .map(|v| v.as_f64().map_or(v.clone(), |x| json!(x)))
                .collect::<Vec<_>>()
        )
        .to_string()
    });
    rows
}

/// What the page shows of `case`, compared with what SQL gives.
fn check(s: &mut Session, case: &Value) -> Result<(), String> {
    let mut names = HashMap::new();
    let run = |s: &mut Session, id: &str, p: &Value| s.execute(id, p).map_err(|e| format!("{id} {p}: {e}"));
    let page = run(
        s,
        "page.add",
        &json!({"display_name": "Case", "width": 2500, "height": 1600}),
    )?;
    let page = page["page"]
        .as_str()
        .or(page["name"].as_str())
        .unwrap_or_default()
        .to_string();
    names.insert("p".to_string(), page.clone());
    run(s, "view.interact", &json!({"action": "page", "page": page}))?;
    for step in case["do"].as_array().into_iter().flatten() {
        let p = placed(s, &page, &step[1], &names)?;
        let r = run(s, step[0].as_str().unwrap_or_default(), &p)?;
        if let (Some(k), Some(v)) = (step[2].as_str(), r["visual"].as_str()) {
            names.insert(k.to_string(), v.to_string());
        }
    }
    let name = |k: &str| names.get(k).cloned().unwrap_or_default();
    let v = shown(s, &page, &name("v"));
    let data = &v["data"];
    if data["status"] != "ok" || data["filters_ignored"] == true || data["truncated"] == true {
        return Err(format!(
            "{} {} {}",
            data["status"], data["reason"], data["filters_ignored_reason"]
        ));
    }
    let want = &case["want"];
    let rows = rows_of(&data["rows"]);
    if want["rows"].is_array() {
        apart("rows", &rows_of(&want["rows"]), &rows)?;
    }
    // a table of nothing has no total
    if want["totals"].is_array() && !(rows.is_empty() && data["totals"].is_null()) {
        apart(
            "total",
            &rows_of(&json!([want["totals"]])),
            &rows_of(&json!([data["totals"]])),
        )?;
    }
    if want["any_order"].is_array() {
        let cells = rows_of(&want["any_order"]);
        let keys = want["fields"].as_array().into_iter().flatten();
        let keys = keys
            .filter(|f| {
                f.as_str()
                    .is_some_and(|f| !f.starts_with('[') && !f.contains('(') && f != "Calc")
            })
            .count();
        // the snapshot's columns come in the order of the visual's roles
        let at = columns(&want["fields"], &data["columns"])?;
        let picked = |rows: &[Vec<Value>]| -> Vec<Vec<Value>> {
            rows.iter()
                .map(|r| {
                    at.iter()
                        .map(|i| r.get(*i).cloned().unwrap_or_default())
                        .collect()
                })
                .collect()
        };
        apart("rows", &unordered(cells, keys), &unordered(picked(&rows), keys))?;
        if want["highlights"].is_array() {
            let join = |rows: &[Vec<Value>], high: &[Vec<Value>]| -> Vec<Vec<Value>> {
                let two = rows.iter().zip(high);
                two.map(|(r, h)| r.iter().take(keys).chain(h.iter().skip(keys)).cloned().collect())
                    .collect()
            };
            let high = picked(&rows_of(&data["highlights"]));
            apart(
                "highlights",
                &unordered(
                    join(&rows_of(&want["any_order"]), &rows_of(&want["highlights"])),
                    keys,
                ),
                &unordered(join(&picked(&rows), &high), keys),
            )?;
        }
    }
    let shape = |i: usize| want["shape"][i].as_u64().unwrap_or(0);
    // the data holds the row levels shown (and one below), the deepest being its rows
    let given = data["columns"].as_array().map_or(0, |c| c.len() as u64);
    let (nr, nc) = (given.saturating_sub(shape(1) + shape(2)), shape(1));
    for level in want["levels"].as_array().into_iter().flatten() {
        let (r, c) = (level["rows"].as_u64(), level["columns"].as_u64());
        if r > Some(shape(3)) {
            continue;
        }
        let what = format!("level {}x{}", level["rows"], level["columns"]);
        let got = if (r, c) == (Some(nr), Some(nc)) {
            rows.clone()
        } else {
            let sub = data["subtotals"].as_array().into_iter().flatten();
            match sub
                .clone()
                .find(|x| x["rows"].as_u64() == r && x["columns"].as_u64() == c)
            {
                Some(x) => rows_of(&x["data"])
                    .into_iter()
                    .map(|row| {
                        let (r, c) = (r.unwrap_or(0), c.unwrap_or(0));
                        let keep = |i: u64| i < r || (nr..nr + c).contains(&i) || i >= nr + nc;
                        row.into_iter()
                            .zip(0..)
                            .filter(|(_, i)| keep(*i))
                            .map(|(v, _)| v)
                            .collect()
                    })
                    .collect(),
                // a waterfall is given its columns where its steps do not add up to them
                None if v["type"] == "waterfallChart" => added(&rows),
                None => return Err(format!("{what} is not there")),
            }
        };
        let keys = usize::try_from(r.unwrap_or(0) + c.unwrap_or(0)).unwrap_or(0);
        // the grand total of nothing is a row of blanks
        let some = |rows: Vec<Vec<Value>>| -> Vec<Vec<Value>> {
            let blank = |r: &Vec<Value>| keys == 0 && r.iter().all(Value::is_null);
            rows.into_iter().filter(|r| !blank(r)).collect()
        };
        let level = some(rows_of(&level["data"]));
        apart(&what, &unordered(level, keys), &unordered(some(got), keys))?;
    }
    // scrolled, a table gives the same rows, and a matrix those of its open members in the same order
    if matches!(v["type"].as_str(), Some("tableEx" | "pivotTable")) && !rows.is_empty() {
        let window = run(
            s,
            "visual.rows",
            &json!({"page": page, "visual": name("v"), "limit": 1000}),
        )?;
        let given = rows_of(&window["data"]["rows"]);
        let open = |r: &&Vec<Value>| v["type"] == "tableEx" || given.contains(r);
        if window["data"]["truncated"] == false {
            let whole: Vec<Vec<Value>> = rows.iter().filter(open).cloned().collect();
            apart("rows of the window", &whole, &given)?;
        }
    }
    if want["lines"].is_array() || want["drawn"].is_object() || want["says"].is_array() {
        let p = json!({"page": page, "system_fonts": false, "text_dump": true});
        let drawn = run(s, "report.render", &p)?;
        let texts: Vec<Run> = drawn["pages"][0]["texts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Run::of)
            .collect();
        if want["lines"].is_array() {
            matrix_lines(&want["lines"], &texts)?;
        }
        chart_words(&want["drawn"], &texts)?;
        for x in want["says"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_f64)
        {
            let near = |(n, half): (f64, f64)| (n - x).abs() <= half + 1e-9 * x.abs();
            if !texts.iter().filter_map(|r| short_number(&r.text)).any(near) {
                let drawn: Vec<&str> = texts.iter().map(|r| r.text.as_str()).collect();
                return Err(format!("SQL {x}, drawn {drawn:?}"));
            }
        }
    }
    if want["list"].is_array() {
        let list = shown(s, &page, &name("list"));
        let one = |v: &Value| -> Vec<Vec<Value>> {
            v.as_array()
                .into_iter()
                .flatten()
                .map(|x| vec![x.clone()])
                .collect()
        };
        let got: Vec<Vec<Value>> = rows_of(&list["data"]["rows"])
            .into_iter()
            .map(|r| r.into_iter().take(1).collect())
            .collect();
        apart("items of the slicer", &one(&want["list"]), &got)?;
    }
    if want["tree"].is_array() {
        let list = shown(s, &page, &name("list"));
        apart(
            "levels of the slicer",
            &rows_of(&want["tree"]),
            &rows_of(&list["data"]["rows"]),
        )?;
    }
    Ok(())
}

/// A text drawn on the page: its words, its middle and its right edge.
#[derive(Debug, Clone)]
struct Run {
    text: String,
    x: f64,
    y: f64,
    right: f64,
}

impl Run {
    fn of(v: &Value) -> Run {
        let n = |k: &str| v[k].as_f64().unwrap_or(0.0);
        Run {
            text: v["t"].as_str().unwrap_or_default().to_string(),
            x: n("x"),
            y: n("y") + n("h") / 2.0,
            right: n("x") + n("w"),
        }
    }
}

/// Runs whose `at` is the same, two pixels apart at most, in the order of `at`.
fn lined(mut runs: Vec<Run>, at: fn(&Run) -> f64) -> Vec<Vec<Run>> {
    runs.sort_by(|a, b| at(a).total_cmp(&at(b)));
    let mut out: Vec<Vec<Run>> = Vec::new();
    for r in runs {
        match out.last_mut() {
            Some(l) if l.last().is_some_and(|p| at(&r) - at(p) <= 2.0) => l.push(r),
            _ => out.push(vec![r]),
        }
    }
    out
}

/// A number as written ("1,234.5", "12.50%"), and half its last digit.
fn number(text: &str) -> Option<(f64, f64)> {
    let plain: String = text.chars().filter(|c| *c != ',').collect();
    let (digits, unit) = match plain.strip_suffix('%') {
        Some(d) => (d, 100.0),
        None => (plain.as_str(), 1.0),
    };
    let x: f64 = digits.parse().ok()?;
    let places = digits.split_once('.').map_or(0, |(_, d)| d.len());
    Some((
        x / unit,
        0.5000001 * 10f64.powi(-i32::try_from(places).ok()?) / unit,
    ))
}

/// A number a card, a gauge or a KPI writes: "1.2K", "$3.45M", "Goal: 12 (+3%)", its first number.
fn short_number(text: &str) -> Option<(f64, f64)> {
    let from = text.find(|c: char| c.is_ascii_digit() || c == '-')?;
    let rest = text.get(from..)?;
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '-' | '.' | ',' | '%')))
        .unwrap_or(rest.len());
    let (x, half) = number(rest.get(..end)?)?;
    let unit = match rest.get(end..)?.chars().next() {
        Some('K') => 1e3,
        Some('M') => 1e6,
        Some('b' | 'B') => 1e9,
        Some('T') => 1e12,
        _ => 1.0,
    };
    Some((x * unit, half * unit))
}

/// The lines of a matrix: each member under the one before, its values from left to right.
fn matrix_lines(want: &Value, texts: &[Run]) -> Result<(), String> {
    let mut lines = lined(texts.to_vec(), |r| r.y);
    for l in &mut lines {
        l.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
    let want = want.as_array().cloned().unwrap_or_default();
    let texts = |l: &[Run]| l.iter().map(|r| r.text.clone()).collect::<Vec<_>>();
    // the lines above are the title and the headers
    let Some(top) = lines.len().checked_sub(want.len()) else {
        return Err(format!("{} lines drawn, SQL {}", lines.len(), want.len()));
    };
    for (w, l) in want.iter().zip(&lines[top..]) {
        let values = w[1].as_array().cloned().unwrap_or_default();
        let right = l.first().is_some_and(|r| w[0] == r.text.as_str())
            && l.len() == values.len() + 1
            && l.iter()
                .skip(1)
                .zip(&values)
                .all(|(r, v)| match (number(&r.text), v.as_f64()) {
                    (Some((x, half)), Some(v)) => (x - v).abs() <= half + 1e-9 * v.abs(),
                    _ => false,
                });
        if !right {
            return Err(format!("matrix line drawn {:?}, SQL {w}", texts(l)));
        }
    }
    Ok(())
}

/// The categories along a chart's axis, the entries of its legend and its small multiples, in order.
fn chart_words(want: &Value, texts: &[Run]) -> Result<(), String> {
    let words = |k: &str| -> Vec<String> {
        let a = want[k].as_array().into_iter().flatten();
        a.filter_map(Value::as_str).map(str::to_string).collect()
    };
    let across = want["across"] == true;
    for k in ["axis", "series", "panels"] {
        let want = words(k);
        if want.is_empty() {
            continue;
        }
        let known: Vec<Run> = texts.iter().filter(|r| want.contains(&r.text)).cloned().collect();
        // a scale down the side is aligned on its right, words along a line on their middle
        let down = k == "axis" && !across;
        let mut lines = lined(known, if down { |r| r.right } else { |r| r.y });
        for l in &mut lines {
            l.sort_by(|a, b| {
                if down {
                    a.y.total_cmp(&b.y)
                } else {
                    a.x.total_cmp(&b.x)
                }
            });
        }
        let lines: Vec<Vec<String>> = lines
            .iter()
            .map(|l| l.iter().map(|r| r.text.clone()).collect())
            .collect();
        let found = match k {
            // the multiples run over several lines, whose categories may bear the same names
            "panels" => follows(&lines.concat(), &want),
            // the end of a legend or of an axis' title may stand on the line
            _ => lines.iter().any(|l| follows(l, &want)),
        };
        if !found {
            return Err(format!("{k} drawn {lines:?}, SQL {want:?}"));
        }
    }
    Ok(())
}

/// Whether `want` stands in `words` in its order, other words apart.
fn follows(words: &[String], want: &[String]) -> bool {
    let mut words = words.iter();
    want.iter().all(|w| words.any(|x| x == w))
}

/// Where each of `fields` stands among the snapshot's columns.
fn columns(fields: &Value, columns: &Value) -> Result<Vec<usize>, String> {
    let names: Vec<&str> = columns
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| c["name"].as_str())
        .collect();
    let mut out: Vec<Option<usize>> = Vec::new();
    for f in fields.as_array().into_iter().flatten() {
        let f = f.as_str().unwrap_or_default();
        let plain = f.trim_end_matches([']', ')']).rsplit('[').next().unwrap_or(f);
        let at = names
            .iter()
            .zip(0..)
            .find(|(n, at)| !out.contains(&Some(*at)) && !f.contains('(') && **n == plain);
        out.push(at.map(|(_, at)| at));
    }
    // an aggregation is named in the reader's words: those have the last places left, in their order, after the
    // levels a drill went through
    let left: Vec<usize> = (0..names.len()).filter(|i| !out.contains(&Some(*i))).collect();
    let mut left = left.into_iter().skip(names.len().saturating_sub(out.len()));
    let out: Vec<usize> = out
        .into_iter()
        .map(|at| at.or_else(|| left.next()).unwrap_or(names.len()))
        .collect();
    if out.iter().any(|i| *i >= names.len()) {
        return Err(format!("columns {names:?} for {fields}"));
    }
    Ok(out)
}

fn session(doc: &Value, model: &str) -> Session {
    let mut s = Session::new();
    for step in doc["models"][model].as_array().into_iter().flatten() {
        let id = step[0].as_str().unwrap_or_default();
        s.execute(id, &step[1])
            .unwrap_or_else(|e| panic!("{model}: {id}: {e}"));
    }
    s
}

#[test]
fn pages_show_what_sql_gives() {
    let text = match std::env::var("BICRAFT_PAGE_SQL") {
        Ok(path) => std::fs::read_to_string(path).unwrap(),
        Err(_) => include_str!("../page_sql/cases.json").to_string(),
    };
    let only = std::env::var("BICRAFT_PAGE_SQL_ONLY").unwrap_or_default();
    let doc: Value = serde_json::from_str(&text).unwrap();
    let cases: Vec<&Value> = doc["cases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["id"].as_str().is_some_and(|id| id.contains(&only)))
        .collect();
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let mut work = Vec::new();
        for model in ["retail", "hospital", "sensors"] {
            let mine: Vec<&Value> = cases.iter().filter(|c| c["model"] == model).copied().collect();
            for part in mine.chunks(mine.len().div_ceil(2).max(1)) {
                let (part, doc) = (part.to_vec(), &doc);
                work.push(scope.spawn(move || {
                    let mut wrong = Vec::new();
                    let mut s = session(doc, model);
                    for c in part {
                        if let Err(e) = check(&mut s, c) {
                            wrong.push(format!("{}: {e}\n    {}", c["id"], c["do"]));
                        }
                        // the next case finds no filter, click or page of this one
                        for (id, p) in [
                            ("view.interact", json!({"action": "reset"})),
                            ("report.clear_filters", json!({})),
                            ("page.remove", json!({"page": "Case"})),
                        ] {
                            s.execute(id, &p).unwrap();
                        }
                    }
                    wrong
                }));
            }
        }
        work.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    assert!(!cases.is_empty());
    assert!(
        wrong.is_empty(),
        "{} of {} cases differ:\n{}",
        wrong.len(),
        cases.len(),
        wrong.join("\n")
    );
}
