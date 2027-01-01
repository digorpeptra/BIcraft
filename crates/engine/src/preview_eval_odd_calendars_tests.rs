//! Time functions over the calendars companies use (G570): retail years of 52 and 53 weeks, ISO
//! weeks, April years over a date table that starts and stops inside a month with facts on both
//! sides, working days with a month missing and a time of day.
//!
//! The expected rows (`tests/odd_calendars/expected.json`, how they were made in its
//! `SOURCE.txt`) come from a program that follows the public reference and shares no code with
//! BIcraft. Each function is asked by total, year, month and day, without the storage engine,
//! then with it and with each fast path that has a switch turned off.

use std::collections::BTreeMap;

use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::super::store::{Codes, ColData};
use super::storage_tests::evaluate;
use crate::Session;
use crate::direct_query::agg_tests::fold_tests::postgres::Source;

/// A column a source holds: its name, its type and its values.
type Told<'a> = (&'a str, &'a str, Vec<CellValue>);

fn expected() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/odd_calendars/expected.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The values of a column written as runs `[value, how many]`.
fn values(c: &Value) -> Vec<CellValue> {
    let mut out = Vec::new();
    for run in c["runs"].as_array().unwrap() {
        let v = match (c["type"].as_str().unwrap(), &run[0]) {
            ("dateTime", v) => CellValue::DateTime(v.as_f64().unwrap()),
            ("int64", v) => CellValue::Int(v.as_i64().unwrap()),
            (_, v) => CellValue::Text(v.as_str().unwrap().into()),
        };
        out.extend(std::iter::repeat_n(v, run[1].as_u64().unwrap() as usize));
    }
    out
}

/// The model `name` of the expected rows with its data in memory: `Sales` related to `Cal` on
/// its order date, and on its ship date by an inactive relationship. The tables `live` names are queried from the source
/// beside, which holds them.
fn session_over(all: &Value, name: &str, live: Option<(&Source, &[&str])>) -> Session {
    let m = all["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == name)
        .unwrap();
    let tables: Vec<Value> = m["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            let columns: Vec<Value> = t["columns"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    let mut col = json!({"name": c["name"], "dataType": c["type"], "sourceColumn": c["name"]});
                    if !c["sort_by"].is_null() {
                        col["sortByColumn"] = c["sort_by"].clone();
                    }
                    col
                })
                .collect();
            let mut part = json!({"name": t["name"], "source": {"type": "m", "expression": "#table({}, {})"}});
            if let Some((source, _)) = live.filter(|(_, of)| of.iter().any(|x| t["name"] == *x)) {
                part["mode"] = json!("directQuery");
                part["source"]["expression"] = json!(format!(
                    "let\n    Source = PostgreSQL.Database(\"{}\", \"shop\"),\n    \
                     T = Source{{[Schema=\"public\", Item=\"{}\"]}}[Data]\nin\n    T",
                    source.server(),
                    t["name"].as_str().unwrap()
                ));
            }
            let mut table = json!({"name": t["name"], "columns": columns, "partitions": [part]});
            if t["name"] == "Cal" {
                let calendars: Vec<Value> = m["calendars"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|c| {
                        let groups: Vec<Value> = c["groups"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|g| json!({"timeUnit": g[0], "primaryColumn": g[1]}))
                            .collect();
                        json!({"name": c["name"], "calendarColumnGroups": groups})
                    })
                    .collect();
                table["calendars"] = json!(calendars);
            } else {
                let mut measures = vec![
                    json!({"name": "Quantity", "expression": "SUM(Sales[Qty])"}),
                    json!({"name": "Shipped",
                           "expression": "CALCULATE([Quantity], USERELATIONSHIP(Sales[ShipDate], Cal[Date]))"}),
                ];
                for (name, dax) in m["measures"].as_object().into_iter().flatten() {
                    measures.push(json!({"name": name, "expression": dax}));
                }
                table["measures"] = json!(measures);
            }
            table
        })
        .collect();
    let auto = name == "auto";
    let relationships = match auto {
        true => json!([]),
        false => json!([
            {"name": "ordered", "fromTable": "Sales", "fromColumn": "OrderDate",
             "toTable": "Cal", "toColumn": "Date"},
            {"name": "shipped", "fromTable": "Sales", "fromColumn": "ShipDate",
             "toTable": "Cal", "toColumn": "Date", "isActive": false}
        ]),
    };
    let model = json!({"name": name, "compatibilityLevel": 1702, "model": {
        "culture": m["culture"], "tables": tables, "relationships": relationships
    }});
    let mut s = Session::new();
    s.model = Some(bicraft_tmsl::read(&model.to_string()).unwrap());
    if auto {
        run(&mut s, "model.set", json!({"auto_date_time": true}));
    }
    if let Some((source, of)) = live {
        let all = m["tables"].as_array().unwrap();
        let tables: Vec<(&str, Vec<Told<'_>>)> = (all.iter())
            .filter(|t| of.iter().any(|x| t["name"] == *x))
            .map(|t| {
                let columns = t["columns"].as_array().unwrap().iter();
                let columns = columns.map(|c| {
                    (
                        c["name"].as_str().unwrap(),
                        c["type"].as_str().unwrap(),
                        values(c),
                    )
                });
                (t["name"].as_str().unwrap(), columns.collect())
            })
            .collect();
        let held: Vec<_> = (tables.iter())
            .map(|(n, c)| (*n, c.iter().map(|(n, t, v)| (*n, *t, v.as_slice())).collect()))
            .collect();
        source.hold(&held, false);
        source.allow(&mut s);
        run(
            &mut s,
            "view.set_direct_query",
            json!({"allow_connectors": ["postgresql"]}),
        );
    }
    fill(&s, m, live.map_or(&[], |(_, of)| of));
    s
}

/// Puts the data of the model `m` in memory, in small segments as a file's, but that of the tables `live`.
fn fill(s: &Session, m: &Value, live: &[&str]) {
    let model = s.model.clone().unwrap();
    for t in m["tables"].as_array().unwrap() {
        if live.iter().any(|x| t["name"] == *x) {
            continue;
        }
        let mut rows = 0;
        let cols = t["columns"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                let v = values(c);
                rows = v.len();
                let mut col = ColData::from_stored(crate::datasrc::stored_values(&model, true, &v)).unwrap();
                col.codes = Codes::pack(&col, 256);
                (c["name"].as_str().unwrap().to_string(), col)
            })
            .collect();
        super::super::inject_table(s, t["name"].as_str().unwrap(), rows, cols);
    }
}

/// The date of day `n` of the model's date table, as DAX and as an answer write it.
fn day(base: i64, n: i64) -> (String, String) {
    let (y, m, d) = super::ymd(base + n);
    (format!("DATE({y}, {m}, {d})"), format!("{y:04}-{m:02}-{d:02}"))
}

/// One question: the query, and the expected values by key.
struct Ask {
    query: String,
    names: Vec<&'static str>,
    want: BTreeMap<String, Vec<Value>>,
}

/// The questions of one grouping of the expected rows.
fn asks(q: &Value, base: i64, time: f64) -> Vec<Ask> {
    let by: Vec<&str> = q["by"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let keys = q["keys"].as_array().unwrap();
    let days = q["days"] == true;
    let mut head = by.iter().map(|c| format!("{c}, ")).collect::<String>();
    if days {
        let list: Vec<String> = keys
            .iter()
            .map(|k| format!("{} + {time}", day(base, k[0].as_i64().unwrap()).0))
            .collect();
        head += &format!("TREATAS({{{}}}, Cal[Date]), ", list.join(", "));
    }
    if let Some(only) = q["only"].as_str() {
        let list: Vec<String> = keys.iter().map(|k| k[0].to_string()).collect();
        head += &format!("TREATAS({{{}}}, {only}), ", list.join(", "));
    }
    let query = |values: &str| match by.is_empty() {
        true => format!("EVALUATE ROW({values})"),
        false => format!("EVALUATE SUMMARIZECOLUMNS({head}{values})"),
    };
    let key = |k: &Value| match days {
        true => json!([day(base, k[0].as_i64().unwrap()).1]).to_string(),
        false => k.to_string(),
    };
    let mut out = Vec::new();
    for (f, rows) in q["tables"].as_object().unwrap() {
        let mut want = BTreeMap::new();
        for (k, r) in keys.iter().zip(rows.as_array().unwrap()) {
            if let Some(r) = r.as_array() {
                let mut r = r.clone();
                for i in [1, 2] {
                    r[i] = json!(day(base, r[i].as_i64().unwrap()).1);
                }
                want.insert(key(k), r);
            }
        }
        out.push(Ask {
            query: query(&format!(
                "\"n\", CALCULATE(COUNTROWS(Cal), {f}), \"lo\", CALCULATE(MIN(Cal[Date]), {f}), \
                 \"hi\", CALCULATE(MAX(Cal[Date]), {f}), \"q\", CALCULATE([Quantity], {f}), \
                 \"s\", CALCULATE([Shipped], {f})"
            )),
            names: vec!["[n]", "[lo]", "[hi]", "[q]", "[s]"],
            want,
        });
    }
    for (f, rows) in q["values"].as_object().unwrap() {
        let mut want = BTreeMap::new();
        for (k, v) in keys.iter().zip(rows.as_array().unwrap()) {
            if !v.is_null() {
                want.insert(key(k), vec![v.clone()]);
            }
        }
        out.push(Ask {
            query: query(&format!("\"v\", {f}")),
            names: vec!["[v]"],
            want,
        });
    }
    out
}

/// A date without its time, a number as such.
fn plain(v: &Value) -> Value {
    match (v.as_str(), v.as_f64()) {
        (Some(t), _) if t.len() >= 19 && t.as_bytes().get(10) == Some(&b'T') => json!(t[..10]),
        (_, Some(x)) if x.fract() == 0.0 => json!(x as i64),
        _ => v.clone(),
    }
}

/// Without the storage engine, with it, then with each fast path that has a switch turned off.
const WAYS: [&str; 4] = ["reference", "storage", "no facts", "no iterx"];

/// What `a` answers otherwise than expected.
fn wrong(ask: &Ask, by: &[&str], a: &Result<Value, String>) -> Option<String> {
    let rows = match a {
        Ok(v) => v["results"][0]["rows"].as_array().cloned().unwrap_or_default(),
        Err(e) => return Some(format!("error: {e}")),
    };
    let mut got = BTreeMap::new();
    for r in &rows {
        // (a column of a table whose name needs quotes comes without them)
        let key: Vec<Value> = by.iter().map(|c| plain(&r[c.replace('\'', "")])).collect();
        let vals: Vec<Value> = ask.names.iter().map(|n| plain(&r[*n])).collect();
        if vals.iter().any(|v| !v.is_null()) {
            got.insert(json!(key).to_string(), vals);
        }
    }
    let keys: std::collections::BTreeSet<&String> = got.keys().chain(ask.want.keys()).collect();
    let bad: Vec<String> = keys
        .into_iter()
        .filter(|k| got.get(*k) != ask.want.get(*k))
        .map(|k| format!("{k}: want {} got {}", json!(ask.want.get(k)), json!(got.get(k))))
        .collect();
    (!bad.is_empty()).then(|| format!("{} keys, {}", bad.len(), bad[..bad.len().min(3)].join("; ")))
}

fn compare(model: &str) {
    compare_over(model, None);
}

/// The same with the tables `live` names queried from the source beside.
fn compare_over(model: &str, live: Option<(&Source, &[&str])>) {
    let all = expected();
    let mut s = session_over(&all, model, live);
    // (sales of days the imported calendar lacks are under no member: the relationship is limited)
    let limited = live.is_some_and(|(_, of)| of == ["Sales"]);
    let m = all["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == model)
        .unwrap();
    let first = m["tables"][0]["columns"][0]["runs"][0][0].as_f64().unwrap();
    let (base, time) = (first.floor() as i64, first.fract());
    let every = std::env::var("BICRAFT_CALENDARS").is_ok_and(|v| v == "all");
    let mut asked = 0usize;
    let mut failures = Vec::new();
    // the automatic date table of the order date, by its name
    let auto = s.model.as_ref().and_then(|m| {
        let t = m.table("Sales")?;
        let v = t.column("OrderDate")?.variations().into_iter().next()?;
        Some(format!("'{}'", m.variation_table("Sales", "OrderDate", &v)?.name))
    });
    let mut n = 0usize;
    for q in all["queries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|q| q["model"] == model)
    {
        let mut q = q.clone();
        for c in q["by"].as_array_mut().unwrap() {
            *c = json!(
                c.as_str()
                    .unwrap()
                    .replace("{auto}", auto.as_deref().unwrap_or_default())
            );
        }
        let q = &q;
        let by: Vec<&str> = q["by"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for mut ask in asks(q, base, time) {
            // (nor is the blank date the first with a value)
            if limited && ask.query.contains("FIRSTNONBLANK") {
                continue;
            }
            if limited {
                ask.want.retain(|k, _| !k.contains("null"));
            }
            // (in the gate one question of five, two ways of the four, in turn)
            n += 1;
            if !every && !n.is_multiple_of(5) {
                continue;
            }
            asked += 1;
            let mut ways: Vec<&str> = match every {
                true => WAYS.to_vec(),
                false => vec![WAYS[asked % 4], WAYS[(asked / 4) % 4]],
            };
            // (once when its two turns are the same way)
            ways.dedup();
            if live.is_some() {
                ways = vec!["storage"];
            }
            for way in ways {
                s.execute("dax.clear_cache", &json!({})).unwrap();
                super::factrows::set_facts_off(way == "no facts");
                super::storage::iterx::set_iterx_off(way == "no iterx");
                let a = evaluate(&mut s, &ask.query, way != "reference");
                super::factrows::set_facts_off(false);
                super::storage::iterx::set_iterx_off(false);
                if let Some(e) = wrong(&ask, &by, &a) {
                    failures.push(format!("{way}: {}\n    {e}", ask.query));
                    break;
                }
            }
        }
    }
    println!("{model}: {asked} asked");
    assert!(asked > 20, "{model}: {asked} asked");
    assert!(
        failures.is_empty(),
        "{} of {asked} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn retail_years_of_52_and_53_weeks_follow_the_reference() {
    compare("retail");
}

#[test]
fn iso_weeks_follow_the_reference() {
    compare("iso");
}

#[test]
fn a_date_table_cut_inside_its_months_follows_the_reference() {
    compare("fiscal");
}

#[test]
fn working_days_with_a_month_missing_follow_the_reference() {
    compare("holes");
}

/// The same with the facts, or every table, queried live from a source: the periods of a visual are those of the rows
/// imported. (The fake source holds days without a time.)
#[test]
fn the_periods_of_a_source_follow_the_reference() {
    let source = Source::start();
    for model in ["retail", "iso", "fiscal"] {
        for live in [&["Sales"][..], &["Cal", "Sales"]] {
            compare_over(model, Some((&source, live)));
        }
    }
}

/// The periods of the calendars that a model names, asked of the plan by blocks with little memory: the expected rows, or that there
/// is no memory; the limit gone, the rows (G1038).
#[test]
fn periods_with_little_memory_follow_the_reference() {
    let all = expected();
    let every = std::env::var("BICRAFT_CALENDARS").is_ok_and(|v| v == "all");
    let (mut right, mut short, mut failures) = (0usize, 0usize, Vec::new());
    for model in ["retail", "iso", "fiscal", "holes"] {
        let mut s = session_over(&all, model, None);
        let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
        s.preview.lock().memory.pool = Some(pool);
        let mut models = all["models"].as_array().unwrap().iter();
        let m = models.find(|m| m["name"] == model).unwrap();
        let first = m["tables"][0]["columns"][0]["runs"][0][0].as_f64().unwrap();
        let (base, time) = (first.floor() as i64, first.fract());
        let of = all["queries"].as_array().unwrap().iter();
        let of = of.filter(|q| q["model"] == model);
        let asked = of.flat_map(|q| {
            let by = q["by"].as_array().unwrap().iter();
            let by: Vec<&str> = by.filter_map(Value::as_str).collect();
            asks(q, base, time).into_iter().map(move |a| (by.clone(), a))
        });
        // (one question of 31 in the gate)
        for (by, ask) in asked.step_by(if every { 1 } else { 31 }) {
            for limit in [Some(200_000), Some(40_000), Some(10_000), Some(1), None] {
                pool.set_limit(limit);
                s.execute("dax.clear_cache", &json!({})).unwrap();
                let a = super::batch::by_plan(|| evaluate(&mut s, &ask.query, true)).0;
                if limit.is_some() && a.as_ref().is_err_and(|e| e.contains("memory")) {
                    short += 1;
                } else if let Some(e) = wrong(&ask, &by, &a) {
                    failures.push(format!("{model} under {limit:?}: {}\n    {e}", ask.query));
                } else {
                    right += 1;
                }
                assert_eq!(pool.stats().class(bicraft_mem::Class::Query), 0, "{}", ask.query);
            }
        }
    }
    println!("{right} right, {short} without memory");
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(right > 20 && short > 20, "{right} right, {short} without memory");
}

#[test]
fn a_column_of_several_moments_a_day_has_all_of_them_in_a_period() {
    compare("moments");
}

/// A number of a visual as a whole number, a date without its time.
fn cells(r: &Value) -> Vec<Value> {
    r.as_array().unwrap().iter().map(plain).collect()
}

/// Every row of a visual, read by windows, with its last window's subtotals.
fn rows(s: &mut Session, visual: &Value) -> (Vec<Vec<Value>>, Value) {
    let mut out = Vec::new();
    loop {
        let p = json!({"page": "Main", "visual": visual, "offset": out.len()});
        let d = run(s, "visual.rows", p)["data"].clone();
        assert_eq!(d["status"], "ok", "{d}");
        out.extend(d["rows"].as_array().unwrap().iter().map(cells));
        if d["truncated"] != true {
            return (out, d["subtotals"].clone());
        }
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Fails with the rows of `want` and `got` that are not in both.
fn same_rows(what: &str, mut want: Vec<Vec<Value>>, mut got: Vec<Vec<Value>>) {
    for rows in [&mut want, &mut got] {
        rows.sort_by_cached_key(|r| json!(r).to_string());
    }
    let only = |a: &[Vec<Value>], b: &[Vec<Value>]| -> Vec<String> {
        a.iter()
            .filter(|r| !b.contains(r))
            .take(4)
            .map(|r| json!(r).to_string())
            .collect()
    };
    assert!(
        want == got,
        "{what}: {} rows for {}\n  only expected {:?}\n  only shown {:?}",
        got.len(),
        want.len(),
        only(&want, &got),
        only(&got, &want)
    );
}

/// A matrix by year and month with last year, a fiscal year to date and 28 days, all its totals;
/// a line of the same by day; a table under every kind of relative date slicer.
#[test]
fn visuals_show_the_same_periods() {
    visuals_over(None);
}

/// The same visuals with the facts, or every table, queried live.
#[test]
fn visuals_of_a_source_show_the_same_periods() {
    let source = Source::start();
    for live in [&["Sales"][..], &["Cal", "Sales"]] {
        visuals_over(Some((&source, live)));
    }
}

fn visuals_over(live: Option<(&Source, &[&str])>) {
    let limited = live.is_some_and(|(_, of)| of == ["Sales"]);
    let all = expected();
    for v in all["visuals"].as_array().unwrap() {
        let model = v["model"].as_str().unwrap();
        let mut s = session_over(&all, model, live);
        let m = all["models"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == model)
            .unwrap();
        let base = m["tables"][0]["columns"][0]["runs"][0][0]
            .as_f64()
            .unwrap()
            .floor() as i64;
        run(&mut s, "report.new", json!({}));
        run(&mut s, "page.add", json!({"display_name": "Main"}));
        let mut add = |kind: &str, fields: &[(&str, &str)]| {
            let fields: Vec<Value> = fields
                .iter()
                .map(|(r, f)| json!({"role": r, "field": f}))
                .collect();
            let p = json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 400, "height": 300,
                           "fields": fields});
            run(&mut s, "visual.add", p)["visual"].clone()
        };
        let level = |i: usize| v["levels"][i].as_str().unwrap();
        let matrix = add(
            "pivotTable",
            &[
                ("Rows", level(0)),
                ("Rows", level(1)),
                ("Values", "[Quantity]"),
                ("Values", "[LY]"),
                ("Values", "[YTD]"),
                ("Values", "[R28]"),
            ],
        );
        let line = add(
            "lineChart",
            &[("Category", "Cal[Date]"), ("Y", "[Quantity]"), ("Y", "[R28]")],
        );
        let slicer = add("slicer", &[("Values", "Cal[Date]")]);
        let table = add("tableEx", &[("Values", "Cal[Date]"), ("Values", "[Quantity]")]);
        run(
            &mut s,
            "visual.expand",
            json!({"page": "Main", "visual": matrix, "role": "Rows", "all": true}),
        );
        for storage in [false, true] {
            run(&mut s, "dax.clear_cache", json!({}));
            super::set_storage_engine(storage);
            let (mut got, subtotals) = rows(&mut s, &matrix);
            for t in subtotals.as_array().unwrap() {
                for r in t["data"].as_array().unwrap() {
                    let mut r = cells(r);
                    let level = t["rows"].as_u64().unwrap() as usize;
                    r[level..2].fill(json!("total"));
                    got.push(r);
                }
            }
            let want = |r: &Value| [cells(&r[0]), cells(&r[1])].concat();
            let want = v["matrix"].as_array().unwrap().iter().map(want);
            let want = want
                .filter(|r: &Vec<Value>| !limited || !r[0].is_null())
                .collect();
            same_rows(&format!("{model} matrix, storage {storage}"), want, got);
            let (got, _) = rows(&mut s, &line);
            let want = |r: &Value| {
                let d = r[0].as_i64().map_or(Value::Null, |n| json!(day(base, n).1));
                vec![d, r[1].clone(), r[2].clone()]
            };
            let want = v["line"].as_array().unwrap().iter().map(want);
            let want = want
                .filter(|r: &Vec<Value>| !limited || !r[0].is_null())
                .collect();
            same_rows(&format!("{model} line, storage {storage}"), want, got);
            super::set_storage_engine(true);
        }
        for r in v["relative"].as_array().unwrap() {
            run(&mut s, "view.set_as_of", json!({"as_of": r["today"]}));
            run(
                &mut s,
                "view.interact",
                json!({"action": "slicer_relative", "page": "Main", "visual": slicer, "range": r["range"],
                       "duration": r["duration"], "period": r["period"]}),
            );
            // (the days in context, which the measures of the table keep)
            let (got, _) = rows(&mut s, &table);
            let sum: i64 = got.iter().filter_map(|r| r[1].as_i64()).sum();
            assert_eq!(sum, r["quantity"].as_i64().unwrap_or(0), "{model} {r}: {got:?}");
            let (first, last) = (
                r["first"].as_str().unwrap_or("9"),
                r["last"].as_str().unwrap_or(""),
            );
            for d in got.iter().map(|g| g[0].as_str().unwrap_or("blank")) {
                assert!(first <= d && d <= last, "{model} {r}: {d} in {got:?}");
            }
        }
    }
}

/// The hidden date table of a date column: whole years around its dates.
#[test]
fn an_automatic_date_table_follows_the_reference() {
    compare("auto");
}

/// The reference takes "any string that resolves to a month/day", in the culture's order.
#[test]
fn a_year_end_is_read_in_the_order_of_its_culture() {
    let end = |culture: Option<&str>| {
        let mut s = Session::new();
        let columns = json!([{"name": "Date", "dataType": "dateTime", "sourceColumn": "Date"}]);
        let partitions = json!([{"name": "Cal", "source": {"type": "calculated",
            "expression": "CALENDAR(DATE(2024, 1, 1), DATE(2024, 12, 31))"}}]);
        let mut m = json!({"tables": [{"name": "Cal", "columns": columns, "partitions": partitions}]});
        if let Some(c) = culture {
            m["culture"] = json!(c);
        }
        let model = json!({"name": "Ends", "compatibilityLevel": 1702, "model": m});
        s.model = Some(bicraft_tmsl::read(&model.to_string()).unwrap());
        move |text: &str| {
            let q = format!(
                "EVALUATE ROW(\"v\", FORMAT(MINX(CALCULATETABLE(STARTOFYEAR(Cal[Date], \"{text}\"), \
                 Cal[Date] = DATE(2024, 12, 1)), Cal[Date]), \"MM-dd\"))"
            );
            evaluate(&mut s, &q, true).map(|v| v["results"][0]["rows"][0]["[v]"].clone())
        }
    };
    let (march_6, june_3) = (Ok(json!("03-07")), Ok(json!("06-04")));
    assert_eq!(end(Some("ja-JP"))("3/6"), march_6);
    assert_eq!(end(None)("3/6"), march_6);
    assert_eq!(end(Some("en-US"))("3/6"), march_6);
    for day_first in ["th-TH", "ar-SA", "fr-FR", "en-GB"] {
        assert_eq!(end(Some(day_first))("3/6"), june_3, "{day_first}");
    }
    // no year has these days
    for text in ["2/31", "6/31", "13/13", "Foo 3", "June"] {
        assert!(end(Some("en-US"))(text).is_err(), "{text}");
    }
}
