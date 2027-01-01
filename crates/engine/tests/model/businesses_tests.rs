//! Twelve businesses whose data looks nothing alike, dirty as real files are, and the fifteen measures
//! people of each trade ask for, against the answers another engine works out from the same raw files
//! (`tests/businesses`, made by `oracles/businesses`; docs/dev/dax-oracle.md, "Twelve businesses").
//! `BICRAFT_BUSINESSES=FOLDER` reads another size, and prints how long each visual takes; the loaded models stay there, for
//! the next run. `BICRAFT_BUSINESSES_ONLY=NAME,…` asks these questions alone, `BICRAFT_BUSINESSES_ALONE=0` none row by row.

use std::path::{Path, PathBuf};
use std::time::Instant;

use serde_json::{Value, json};

use crate::everyday_tests::{as_a_visual, differences, row_by_row};
use crate::tempdir::TempDir;
use bicraft_engine::Session;

/// The model of a folder, its files loaded through their Power Query, saved and opened again.
fn loaded(folder: &Path, name: &str, dir: &TempDir) -> Session {
    let kept = std::env::var_os("BICRAFT_BUSINESSES").map(|_| folder.join(format!("{name}.pbix")));
    if let Some(kept) = kept.as_ref().filter(|k| k.exists()) {
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": kept})).unwrap();
        return s;
    }
    let bim = std::fs::read_to_string(folder.join(format!("{name}.bim"))).unwrap();
    let place = format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR);
    let place = json!(place.replace('"', "\"\"")).to_string();
    let bim = bim.replace("@FOLDER@", place.trim_matches('"'));
    let path = dir.path().join(format!("{name}.bim"));
    std::fs::write(&path, bim).unwrap();
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{name}: {id}: {e}"))
    };
    run(&mut s, "file.open", json!({"path": path, "data_root": folder}));
    let pbix = dir.path().join(format!("{name}.pbix"));
    // the tables are loaded as the file is saved
    let began = Instant::now();
    run(&mut s, "file.save_as", json!({"path": pbix}));
    if std::env::var_os("BICRAFT_BUSINESSES").is_some() {
        println!(
            "{name}: loaded and saved in {:.1} s",
            began.elapsed().as_secs_f64()
        );
    }
    if let Some(kept) = kept {
        // (whole or not there, should the run be stopped)
        let part = kept.with_extension("part");
        std::fs::copy(&pbix, &part).unwrap();
        std::fs::rename(&part, &kept).unwrap();
    }
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": pbix}));
    s
}

/// The question's own measure, as a visual of a page: what the page holds is what SQL gives.
fn on_a_page(s: &mut Session, q: &Value) -> Result<f64, String> {
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).map_err(|e| format!("{id}: {e}"));
    let name = q["id"].as_str().unwrap();
    let show = q["show"].as_str().unwrap();
    let page = run(
        s,
        "page.add",
        json!({"display_name": name, "width": 2000, "height": 1500}),
    )?;
    let page = page["page"]
        .as_str()
        .or(page["name"].as_str())
        .unwrap()
        .to_string();
    run(s, "view.interact", json!({"action": "page", "page": page}))?;
    let roles: &[&str] = match show {
        "tableEx" => &["Values", "Values", "Values"],
        "pivotTable" => &["Rows", "Columns"],
        _ => &["Category", "Series"],
    };
    let by = q["by"].as_array().unwrap();
    let mut fields: Vec<Value> = by
        .iter()
        .zip(roles)
        .map(|(f, role)| json!({"role": role, "field": f.as_str().unwrap().replace('\'', "")}))
        .collect();
    let value = if matches!(show, "tableEx" | "pivotTable") {
        "Values"
    } else {
        "Y"
    };
    fields.push(json!({"role": value, "field": format!("[{name}]")}));
    for f in q["slicer"].as_array().unwrap() {
        let field = f[0].as_str().unwrap().replace('\'', "");
        run(
            s,
            "page.filter",
            json!({"page": page, "field": field, "in": f[1]}),
        )?;
    }
    run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": show, "x": 0, "y": 0, "width": 1900, "height": 1400, "fields": fields}),
    )?;
    run(s, "dax.clear_cache", json!({}))?;
    let began = Instant::now();
    let data = loop {
        let snap = s.snapshot();
        let pages = snap["report"]["pages"].as_array().unwrap();
        let of = pages.iter().find(|p| p["name"] == page.as_str()).unwrap();
        let data = &of["visuals"][0]["data"];
        if !data.is_null() {
            break data.clone();
        }
        if began.elapsed().as_secs() > 300 {
            return Err("no data after 300 s".into());
        }
    };
    let took = began.elapsed().as_secs_f64();
    run(s, "page.remove", json!({"page": page}))?;
    if data["status"] != "ok" || data["filters_ignored"] == true || data["truncated"] == true {
        return Err(format!("{} {} {took:.1} s", data["status"], data["reason"]));
    }
    let n = by.len();
    // a page writes a day without its hours
    let day = |v: &Value| match v.as_str() {
        Some(t) if t.len() == 10 && t.as_bytes()[4] == b'-' && t.as_bytes()[7] == b'-' => {
            json!(format!("{t}T00:00:00"))
        }
        _ => v.clone(),
    };
    let shown = data["rows"].as_array().unwrap().iter();
    let got = shown
        .map(|r| {
            let mut row = vec![json!(n)];
            row.extend(r.as_array().unwrap().iter().map(day));
            row
        })
        .filter(|r: &Vec<Value>| !r[r.len() - 1].is_null())
        .collect();
    let expected = q["rows"].as_array().unwrap().iter();
    let expected = expected
        .map(|r| r.as_array().unwrap().clone())
        .filter(|r| r[0] == n && !r[r.len() - 1].is_null())
        .collect();
    differences(got, expected).map(|()| took)
}

/// What a slow question spends its time on, as the engine's own trace tells it.
fn cause(s: &mut Session, q: &Value) -> String {
    let by: Vec<&str> = q["by"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let query = format!(
        "EVALUATE SUMMARIZECOLUMNS({}, \"v\", [{}])",
        by.join(", "),
        q["id"].as_str().unwrap()
    );
    s.execute("dax.clear_cache", &json!({})).unwrap();
    match s.execute("dax.evaluate", &json!({"query": query, "detail": true})) {
        Ok(v) => {
            let d = &v["detail"];
            let kind = |r: &Value| format!("{} {}", r["kind"], r["function"]);
            let mut kinds: Vec<(String, usize)> = Vec::new();
            for k in d["requests"].as_array().into_iter().flatten().map(kind) {
                match kinds.iter_mut().find(|(x, _)| *x == k) {
                    Some((_, n)) => *n += 1,
                    None => kinds.push((k, 1)),
                }
            }
            format!(
                "{} ms, of which storage {}; {} requests ({} from the cache), {} rows scanned, {} materialized; {kinds:?}",
                d["total_ms"],
                d["storage_ms"],
                d["storage_requests"],
                d["cache_hits"],
                d["rows_scanned"],
                d["rows_materialized"]
            )
        }
        Err(e) => e,
    }
}

/// Whether an answer was given up for its time: a question of speed, told apart from a wrong answer.
fn too_long(e: &str) -> bool {
    e.contains("more than its budget") || e.contains("than the preview allows") || e.contains("no data after")
}

fn check(name: &str) {
    let other = std::env::var_os("BICRAFT_BUSINESSES").map(PathBuf::from);
    let here = || Path::new(crate::ENGINE).join("tests/businesses");
    let folder = other.clone().unwrap_or_else(here).join(name);
    let dir = TempDir::new("engine-businesses");
    let mut s = loaded(&folder, name, &dir);
    let doc = std::fs::read_to_string(folder.join(format!("{name}.json"))).unwrap();
    let doc: Value = serde_json::from_str(&doc).unwrap();
    let only = std::env::var("BICRAFT_BUSINESSES_ONLY").ok();
    let by_rows = std::env::var("BICRAFT_BUSINESSES_ALONE").map_or(true, |v| v != "0");
    let mut wrong = Vec::new();
    let questions = doc["questions"].as_array().unwrap();
    for q in questions {
        let id = q["id"].as_str().unwrap();
        if only.as_deref().is_some_and(|o| o.split(',').all(|o| o != id)) {
            continue;
        }
        let mut told = |way: &str, e: String| {
            if other.is_some() && too_long(&e) {
                println!("{name} | {id} | {way} | TOO LONG {e}");
            } else {
                wrong.push(format!("{name}/{id} {way}: {e}"));
            }
        };
        let page = on_a_page(&mut s, q);
        let slow = page.as_ref().map_or(true, |took| *took > 0.5);
        match page {
            Ok(took) if other.is_some() => println!("{name} | {id} | on a page | {took:.3} s"),
            Ok(_) => {}
            Err(e) => told("on a page", e),
        }
        let began = Instant::now();
        s.execute("dax.clear_cache", &json!({})).unwrap();
        let visual = as_a_visual(&mut s, q);
        if other.is_some() {
            println!(
                "{name} | {id} | with its totals | {:.3} s",
                began.elapsed().as_secs_f64()
            );
        }
        // (asked cell by cell, it would be given up as well)
        let given_up = other.is_some() && visual.as_ref().is_err_and(|e| too_long(e));
        if let Err(e) = visual {
            told("as a visual", e);
        }
        if q["alone"] == true
            && !given_up
            && by_rows
            && let Err(e) = row_by_row(&mut s, q)
        {
            told("row by row", e);
        }
        if other.is_some() && slow && !given_up {
            println!("{name} | {id} | why | {}", cause(&mut s, q));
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

macro_rules! businesses {
    ($($name:ident),*) => {
        $(#[test]
        fn $name() {
            check(stringify!($name));
        })*
    };
}

businesses!(
    stays,
    payroll,
    meters,
    ledger,
    parts,
    calls,
    subscriptions,
    lots,
    marks,
    claims,
    sessions,
    building
);

/// `ALLSELECTED` inside rows over two tables restores them, when they are every combination and when some
/// are missing.
#[test]
fn allselected_inside_rows_of_two_tables() {
    let dir = TempDir::new("engine-businesses");
    let folder = Path::new(crate::ENGINE).join("tests/businesses/marks");
    let mut s = loaded(&folder, "marks", &dir);
    let mut ask = |q: &str| s.execute("dax.evaluate", &json!({"query": q}));
    let classes = "FILTER(VALUES(Pupil[Class]), Pupil[Class] IN {\"5A\", \"6A\"})";
    let crossed = format!(
        "EVALUATE ADDCOLUMNS(CROSSJOIN({classes}, VALUES(Subject[Subject])), \"n\", {{n}}) \
         ORDER BY Pupil[Class], Subject[Subject]"
    );
    let n = "CALCULATE(COUNTROWS(Mark), ALLSELECTED(Pupil[Class]))";
    let both = "CALCULATE(COUNTROWS(Mark), Pupil[Class] IN {\"5A\", \"6A\"})";
    let selected = ask(&crossed.replace("{n}", n)).unwrap();
    assert_eq!(
        selected["results"],
        ask(&crossed.replace("{n}", both)).unwrap()["results"]
    );
    assert_eq!(selected["results"][0]["row_count"], 10);
    // the two classes, but for one subject of one of them
    let holed = format!(
        "EVALUATE ADDCOLUMNS(FILTER(CROSSJOIN({classes}, VALUES(Subject[Subject])), \
         NOT (Pupil[Class] = \"5A\" && Subject[Subject] = \"Biology\")), \"n\", {{n}})"
    );
    let v = ask(&holed.replace("{n}", n)).unwrap();
    assert_eq!(v["results"][0]["row_count"], 9);
    assert_eq!(v["results"], ask(&holed.replace("{n}", both)).unwrap()["results"]);
}

/// A measure asked for each row of a table of more than 8,192 rows reads the facts a few times,
/// not once a row.
#[test]
fn a_measure_for_each_row_of_a_large_table_shares_its_scans() {
    let dir = TempDir::new("engine-businesses");
    let table = |name: &str, columns: &[&str], dax: &str| {
        let column = |c: &&str| {
            json!({"type": "calculatedTableColumn", "name": c, "dataType": "int64",
                   "isNameInferred": true, "isDataTypeInferred": true, "sourceColumn": format!("[{c}]")})
        };
        json!({"name": name, "columns": columns.iter().map(column).collect::<Vec<_>>(),
               "partitions": [{"name": name, "source": {"type": "calculated", "expression": dax}}]})
    };
    let lots = r#"SELECTCOLUMNS(GENERATESERIES(1, 9000), "Lot", [Value], "Expiry", MOD([Value] * 7, 1000))"#;
    let moves = r#"SELECTCOLUMNS(GENERATESERIES(1, 18000), "Lot", MOD([Value], 9000) + 1,
        "Day", MOD([Value] * 3, 700), "Units", MOD([Value], 5) - 1)"#;
    let bim = json!({"name": "Lots", "compatibilityLevel": 1600, "model": {"culture": "en-US",
        "tables": [table("Lot", &["Lot", "Expiry"], lots), table("Movement", &["Lot", "Day", "Units"], moves)],
        "relationships": [{"name": "r", "fromTable": "Movement", "fromColumn": "Lot", "toTable": "Lot", "toColumn": "Lot"}]}});
    let path = dir.path().join("lots.bim");
    std::fs::write(&path, bim.to_string()).unwrap();
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    let query = r#"EVALUATE ROW("n", COUNTROWS(FILTER(Lot, Lot[Expiry] > 10 && CALCULATE(SUM(Movement[Units]), Movement[Day] <= 300) > 0)))"#;
    let v = s
        .execute("dax.evaluate", &json!({"query": query, "detail": true}))
        .unwrap();
    // the same worked out here
    let units = |lot: i64| {
        [lot - 1, lot - 1 + 9000, lot - 1 + 18000]
            .iter()
            .filter(|v| (1..=18000).contains(*v) && *v * 3 % 700 <= 300)
            .map(|v| v % 5 - 1)
            .sum::<i64>()
    };
    let expected = (1..=9000).filter(|l| l * 7 % 1000 > 10 && units(*l) > 0).count();
    assert_eq!(v["results"][0]["rows"][0]["[n]"], json!(expected), "{v}");
    let scanned = v["detail"]["rows_scanned"].as_u64().unwrap();
    assert!(scanned < 100 * 18_000, "{scanned} rows scanned");
}
