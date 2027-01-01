//! What is written of a visual, and what a long one is made of, against the query that says the same (G1328): its first
//! rows alone, its windows, every cut of the plan drawn at random, an exported file, the records behind a mark.
//! Role: check visual query

use std::sync::Arc;

use bicraft_env::seams::{self, Draw};
use serde_json::{Value, json};

use super::clicks::end;
use super::kinds::{Given, Shown, answer, given, kind, ways};
use super::*;

const SHAPES: [&str; 7] = [
    "tableEx",
    "pivotTable",
    "lineChart",
    "clusteredBarChart",
    "lineStackedColumnComboChart",
    "multiRowCard",
    "bicraftMatrix",
];

/// What is wrong of a visual: its session, its name, what it shows, its filter and its number.
type Judged<'a> = &'a mut dyn FnMut(&mut Session, &str, &Shown, &Given, usize) -> Vec<String>;

/// Each visual of the shapes, filtered, given to `of`, which says what it finds wrong.
fn each(of: Judged<'_>) {
    let mut s = sold();
    let first = json!({"table": "Sales", "name": "First", "expression": "MIN(Sales[Day])"});
    run(&mut s, "measure.add", first);
    let measures: Vec<String> = MEASURES.iter().map(|(n, _)| format!("[{n}]")).collect();
    let (mut wrong, mut compared) = (BTreeMap::new(), 0);
    let pools: [&[&str]; 3] = [
        &["Cal[Month]", "Land[Land]", "Sales[Kind]"],
        &["Land[Zone]", "Land[Land]"],
        &["Sales[Kind]", "Cal[Day]"],
    ];
    for (k, name) in SHAPES.iter().enumerate() {
        let t = kind(name);
        for (p, by) in pools.iter().enumerate() {
            for (g, filter) in given().iter().enumerate() {
                for m in 0..measures.len() {
                    if !is_drawn(m + g * 3 + p * 5 + k, 5) {
                        continue;
                    }
                    let values = [0, 4, 9, 6].map(|i| measures[(m + i) % measures.len()].as_str());
                    for (w, shown) in ways(&t, by, &values).iter().enumerate() {
                        if !is_drawn(w + m + g + p, 3) {
                            continue;
                        }
                        let v = shown.add(&mut s, filter);
                        let told = of(&mut s, &v, shown, filter, compared);
                        compared += 1;
                        if !told.is_empty() {
                            wrong.insert(format!("{shown:?}, filter {}", filter.name), told);
                        }
                        run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
                    }
                }
            }
        }
    }
    end(wrong, compared);
}

#[test]
fn a_visual_cut_anywhere_has_the_figures_of_its_query() {
    each(&mut |s, v, shown, g, n| {
        let cuts = Arc::new(Draw::of(n as u64 + 1));
        super::super::set_first_rows((n % 2 == 0).then_some(true));
        let d = seams::with(Some(cuts), || asked(s, v));
        super::super::set_first_rows(None);
        shown.compared(s, g, &d)
    });
}

#[test]
fn the_windows_of_a_visual_are_the_rows_of_its_query() {
    each(&mut |s, v, shown, g, n| {
        // (a chart is scrolled by its categories)
        let charted = ["lineChart", "clusteredBarChart", "lineStackedColumnComboChart"];
        if charted.contains(&shown.kind.as_str()) && !shown.by.iter().any(|(r, _)| r == "Category") {
            return Vec::new();
        }
        // (BIcraft's matrix is read whole: `visual.rows` gives its first rows)
        let of_rows = shown.by.iter().any(|(r, _)| r == "Rows");
        if shown.kind.starts_with("bicraftMatrix") || shown.kind == "pivotTable" && !of_rows {
            return Vec::new();
        }
        let size = n % 5 + 1;
        let (mut rows, mut from, mut first) = (Vec::new(), 0, None);
        let mut levels: BTreeMap<(String, String), Vec<Value>> = BTreeMap::new();
        loop {
            let at = json!({"page": "Main", "visual": v, "offset": from, "limit": size});
            let d = run(s, "visual.rows", at)["data"].take();
            if d["status"] != "ok" {
                return vec![format!("no window: {d}")];
            }
            let these = d["rows"].as_array().cloned().unwrap_or_default();
            from += size;
            let last = match d["body"]["rows"].as_u64() {
                Some(all) => from as u64 >= all,
                None => these.is_empty(),
            };
            rows.extend(these);
            // (the subtotals of each window are those of its rows)
            for l in d["subtotals"].as_array().into_iter().flatten() {
                let of: &mut Vec<Value> = levels
                    .entry((l["rows"].to_string(), l["columns"].to_string()))
                    .or_default();
                for r in l["data"].as_array().unwrap() {
                    if !of.contains(r) {
                        of.push(r.clone());
                    }
                }
            }
            first.get_or_insert(d);
            if last || from > 200 {
                break;
            }
        }
        let mut d = first.unwrap();
        d["rows"] = json!(rows);
        for l in d["subtotals"].as_array_mut().into_iter().flatten() {
            l["data"] = json!(levels[&(l["rows"].to_string(), l["columns"].to_string())]);
        }
        shown.compared(s, g, &d)
    });
}

#[test]
fn what_is_exported_of_a_visual_is_what_its_query_gives() {
    each(&mut |s, v, shown, g, _| {
        let report = s.report.as_ref().unwrap();
        let page = &report.pages[0];
        let of = page.visuals.iter().find(|x| x.name == v).unwrap();
        let level = super::super::at_drill_level(of);
        let mut d = super::super::export_rows(s, report, page, level.as_ref().unwrap_or(of), false, 30_000);
        // (a file has no total)
        d["subtotals"].take();
        let totals = json!({"page": "Main", "visual": v});
        if shown.kind == "tableEx" {
            d["totals"] = run(s, "visual.rows", totals)["data"]["totals"].take();
        }
        shown.compared(s, g, &d)
    });
}

/// The rows of the facts behind the marks of a visual are those of its filters and of the mark.
#[test]
fn the_records_of_a_mark_are_the_rows_behind_it() {
    each(&mut |s, v, shown, g, n| {
        let d = asked(s, v);
        let Some(rows) = d["rows"].as_array().filter(|r| !r.is_empty()) else {
            return Vec::new();
        };
        if shown.values.is_empty() || shown.by.is_empty() {
            return Vec::new();
        }
        let row = &rows[n % rows.len()];
        let point: Vec<Value> = (0..shown.by.len())
            .map(|i| json!({"c": i, "v": row[i]}))
            .collect();
        let at = json!({"page": "Main", "visual": v, "point": point, "measure": "Total"});
        let r = match s.execute("visual.records", &at) {
            Ok(r) => r,
            // (a value that is not shown has no mark)
            Err(_) => run(
                s,
                "visual.records",
                json!({"page": "Main", "visual": v, "point": point}),
            ),
        };
        // (a condition that the table read cannot be filtered by is told)
        if r["table"] != "Sales" && r["not_applied"].as_array().is_some_and(|n| !n.is_empty()) {
            return Vec::new();
        }
        let text = |x: &Value| match x {
            Value::String(t) => format!("\"{t}\""),
            x => x.to_string(),
        };
        let mark = shown.by.iter().enumerate().map(|(i, (_, c))| match c.as_str() {
            "Cal[Day]" => {
                let d = row[i].as_str().unwrap();
                format!("TREATAS({{DATE({}, {}, {})}}, {c})", &d[..4], &d[5..7], &d[8..10])
            }
            c => format!("TREATAS({{{}}}, {c})", text(&row[i])),
        });
        let sets: Vec<String> = shown.sets(g).into_iter().chain(mark).collect();
        // (the table that the measure reads)
        let q = format!(
            "CALCULATETABLE({}, {})",
            r["table"].as_str().unwrap(),
            sets.join(", ")
        );
        let want = answer(s, &q);
        let got = r["rows"].as_array().unwrap().iter();
        let got = told(got.map(|r| r.as_array().unwrap().iter().collect()));
        let want = told(want.iter().map(|r| r.iter().collect()));
        match got == want {
            true => Vec::new(),
            false => vec![format!(
                "{got:?}\n   is not {want:?}\n   of {q}\n   but of {}",
                r["query"]
            )],
        }
    });
}
