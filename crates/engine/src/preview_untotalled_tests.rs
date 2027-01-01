//! A total that could not be computed is not the sum of the rows (docs/dev/render.md "A total that is not there"):
//! what a
//! table or a matrix writes when the time or the memory ends at each of its questions, or in the middle of one, is
//! what it writes when nothing ends, or that it was not computed. And the totals of a visual filtered by a measure.

use std::collections::{BTreeMap, HashMap};

use bicraft_render::{FontBook, RenderOptions};
use serde_json::{Value, json};

use super::general;
use super::general::batch::refuse_after;
use super::grid_tests::{add, run};
use super::said_tests::{asked, fields, named, refusals};
use crate::Session;

const NOT: &str = "Not computed";

/// The words visual `v` draws of page `Main` when its data is `d`, and what its note says.
fn drawn(snap: &Value, v: &str, d: &Value) -> (Vec<String>, String) {
    let mut snap = snap.clone();
    let visuals = snap["report"]["pages"][0]["visuals"].as_array_mut().unwrap();
    visuals.retain(|x| x["name"] == v);
    visuals[0]["data"] = d.clone();
    let opts = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    let img = bicraft_render::render_page(&snap, 0, &none, &FontBook::bundled_only(), &opts).unwrap();
    let note = img.visuals[0].note.clone().unwrap_or_default();
    (img.texts.into_iter().map(|t| t.text).collect(), note)
}

/// How many times each text is written.
fn counted(texts: &[String]) -> BTreeMap<&str, usize> {
    let mut out = BTreeMap::new();
    for t in texts {
        *out.entry(t.as_str()).or_default() += 1;
    }
    out
}

/// Whether `t` reads as a figure.
fn figure(t: &str) -> bool {
    t.contains(|c: char| c.is_ascii_digit()) && !t.starts_with(['P', 'R', 'C'])
}

/// Every kind of value.
const VALUES: [&str; 14] = [
    "[Total]",
    "[Units]",
    "[Lines]",
    "[Cost]",
    "[Average]",
    "[R1]",
    "[Share]",
    "[Products]",
    "[Last day]",
    "[Mixed]",
    "Avg(Sales[Amount])",
    "Min(Sales[Qty])",
    "Count(Sales[Product])",
    "Sum(Sales[Qty])",
];

/// Tables and matrices of the values `of`.
fn visuals(s: &mut Session, of: &[&str]) -> Vec<String> {
    let shapes: [(&str, &[(&str, &str)]); 5] = [
        ("tableEx", &[("Values", "Product[Category]")]),
        (
            "tableEx",
            &[("Values", "Product[Category]"), ("Values", "Sales[Region]")],
        ),
        (
            "pivotTable",
            &[("Rows", "Product[Category]"), ("Rows", "Sales[Region]")],
        ),
        (
            "pivotTable",
            &[("Rows", "Product[Category]"), ("Columns", "Sales[Region]")],
        ),
        (
            crate::table_pack::matrix::GUID,
            &[("rows", "Product[Category]"), ("columns", "Sales[Region]")],
        ),
    ];
    let mut out = Vec::new();
    for (ty, by) in shapes {
        for some in of.chunks(3) {
            let role = if ty == crate::table_pack::matrix::GUID {
                "values"
            } else {
                "Values"
            };
            let mut f = by.to_vec();
            f.extend(some.iter().map(|x| (role, *x)));
            let v = add(s, "Main", ty, fields(&f));
            let size = json!({"page": "Main", "visuals": [{"visual": v, "width": 1200, "height": 700, "x": 0, "y": 0}]});
            run(s, "visual.move", size);
            out.push(v);
        }
    }
    out
}

/// What `got` writes that `whole` does not, but for the words of a missing total.
fn invented(whole: &[String], got: &[String]) -> Vec<String> {
    let (w, g) = (counted(whole), counted(got));
    let more = |(t, n): (&&str, &usize)| (*n > w.get(*t).copied().unwrap_or(0)).then(|| t.to_string());
    g.iter().filter_map(more).filter(|t| figure(t)).collect()
}

#[test]
fn a_total_that_could_not_be_computed_is_never_another_figure() {
    let mut s = named(400);
    let all = visuals(&mut s, &VALUES);
    let snap = s.snapshot();
    let (mut wrong, mut missing, mut kept) = (Vec::new(), 0, 0);
    let mut check = |v: &str, whole: &Value, (texts, at): (&[String], String), got: &Value| {
        if got["status"] != "ok" || got == whole {
            return;
        }
        let (now, note) = drawn(&snap, v, got);
        let made = invented(texts, &now);
        if !made.is_empty() {
            wrong.push(format!("{v} {at}: {made:?}"));
        }
        match now.iter().any(|t| t == NOT) {
            true => {
                missing += 1;
                assert!(note.contains("totals not computed: "), "{v} {at}: {note}");
            }
            // what the rows add up to is there
            false => kept += 1,
        }
    };
    // (a matrix asks for its cells and its levels in one question, or for each level by itself)
    for (v, alone) in all.iter().flat_map(|v| [(v, false), (v, true)]) {
        general::level_values::set_levels_alone(alone);
        let whole = asked(&s, v);
        assert_eq!(whole["status"], "ok", "{whole}");
        let (texts, _) = drawn(&snap, v, &whole);
        assert!(!texts.iter().any(|t| t == NOT));
        for why in refusals() {
            for n in 0..12 {
                refuse_after(Some((n, why.clone())));
                let got = asked(&s, v);
                let all = refuse_after(None).is_some();
                check(v, &whole, (&texts, format!("question {n}")), &got);
                if all {
                    break;
                }
            }
        }
        // in the middle of a question, wherever it is
        for n in (1..400).step_by(23) {
            general::stop_after(Some((n, general::TIME_CAP)));
            let got = asked(&s, v);
            general::stop_after(None);
            check(v, &whole, (&texts, format!("look {n}")), &got);
        }
    }
    general::level_values::set_levels_alone(false);
    assert!(
        wrong.is_empty(),
        "{} invented:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
    assert!(missing > 50 && kept > 0, "{missing} {kept}");
}

/// The rows of a table are all there, and the value adds the rows of a table up: they give the total.
#[test]
fn what_the_rows_add_up_to_is_a_total() {
    let mut s = named(400);
    let v = add(
        &mut s,
        "Main",
        "tableEx",
        fields(&[
            ("Values", "Product[Category]"),
            ("Values", "[Units]"),
            ("Values", "Sum(Sales[Qty])"),
            ("Values", "[Average]"),
        ]),
    );
    // a product is on several lines, so counting them by day counts it again
    let whole = asked(&s, &v);
    refuse_after(Some((1, refusals()[0].clone())));
    let got = asked(&s, &v);
    refuse_after(None);
    let missing = |i: usize| got["columns"][i]["total_missing"].clone();
    assert!(got["totals"].is_null(), "{got}");
    assert_eq!((missing(1), missing(2)), (Value::Null, Value::Null), "{got}");
    assert_eq!(missing(3), json!([[0, 0]]), "{got}");
    let (texts, _) = drawn(&s.snapshot(), &v, &got);
    let total = whole["totals"][1].as_i64().unwrap().to_string();
    assert!(
        texts.iter().filter(|t| t.replace(',', "") == total).count() >= 2,
        "{texts:?} {total}"
    );
}

/// The value of DAX `expression`.
fn dax(s: &mut Session, expression: &str) -> f64 {
    let r = run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE ROW(\"x\", {expression})")}),
    );
    let row = &r["results"][0]["rows"][0];
    let x = row.as_object().and_then(|o| o.values().next()).unwrap_or(&row[0]);
    x.as_f64().unwrap_or_else(|| panic!("{r}"))
}

fn close(a: &Value, b: f64) -> bool {
    a.as_f64()
        .is_some_and(|a| (a - b).abs() < 1e-9 * b.abs().max(1.0))
}

/// The total of a visual filtered by a measure is that of the groups it shows: Power BI filters the visual's query by
/// them. It was the sum of the rows, of averages too, and nothing said so.
#[test]
fn a_visual_filtered_by_a_measure_has_the_totals_of_the_groups_it_shows() {
    let mut s = named(400);
    let by = [("Values", "Product[Category]"), ("Values", "Sales[Region]")];
    let of = [
        ("Values", "[Average]"),
        ("Values", "[Products]"),
        ("Values", "[Units]"),
    ];
    let table = add(&mut s, "Main", "tableEx", fields(&[&by[..], &of[..]].concat()));
    let matrix = [("Rows", "Product[Category]"), ("Columns", "Sales[Region]")];
    let matrix = add(
        &mut s,
        "Main",
        "pivotTable",
        fields(&[&matrix[..], &of[..]].concat()),
    );
    let all = asked(&s, &table);
    for v in [&table, &matrix] {
        run(
            &mut s,
            "visual.filter",
            json!({"page": "Main", "visual": v, "field": "[Units]", "op": ">", "value": 75}),
        );
    }
    let kept = "FILTER(KEEPFILTERS(SUMMARIZE(Sales, Product[Category], Sales[Region])), [Units] > 75)";
    let d = asked(&s, &table);
    let rows = d["rows"].as_array().unwrap();
    assert!(
        rows.len() > 1 && rows.len() < all["rows"].as_array().unwrap().len(),
        "{d}"
    );
    let m = asked(&s, &matrix);
    let grand = m["subtotals"].as_array().unwrap();
    let grand = grand
        .iter()
        .find(|l| l["rows"] == 0 && l["columns"] == 0)
        .unwrap();
    // (in a matrix it is on the groups of the rows: each keeps all its columns)
    let lines = "FILTER(KEEPFILTERS(VALUES(Product[Category])), [Units] > 75)";
    for (i, x) in ["[Average]", "[Products]", "[Units]"].iter().enumerate() {
        let want = dax(&mut s, &format!("CALCULATE({x}, {kept})"));
        assert!(close(&d["totals"][2 + i], want), "{x} {want}: {}", d["totals"]);
        let line = dax(&mut s, &format!("CALCULATE({x}, {lines})"));
        assert!(close(&grand["data"][0][2 + i], line), "{x} {line}: {grand}");
        // (the test's groups tell the ways apart)
        assert!(!close(&all["totals"][2 + i], want), "{x}");
    }
    // by category: all its regions
    let level = m["subtotals"].as_array().unwrap();
    let level = level
        .iter()
        .find(|l| l["rows"] == 1 && l["columns"] == 0)
        .unwrap();
    for r in level["data"].as_array().unwrap() {
        let Some(c) = r[0].as_str() else { continue };
        let one = format!("CALCULATE([Average], Product[Category] = \"{c}\")");
        let want = dax(&mut s, &one);
        assert!(close(&r[2], want), "{c} {want}: {r}");
    }
}

/// The rows of a visual filtered by a measure are the groups this keeps, whatever else the visual shows: beside a measure that goes
/// back to what is selected, or that has a value without a sale, the other pairs of a day and a land came back (G1328).
#[test]
fn a_group_that_a_measure_filter_leaves_out_stays_out_beside_any_measure() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Pairs"}));
    run(&mut s, "report.new", json!({"pages": ["Main"]}));
    let table = |name: &str, csv: &str| json!({"name": name, "csv": csv});
    let sales = "Day,Land,Shop,Amount\n1,DE,a,27\n1,IT,a,33\n2,FR,b,20\n2,IT,b,14\n3,FR,a,19\n3,DE,b,7\n3,IT,a,17\n4,DE,a,39\n";
    run(
        &mut s,
        "table.import",
        table("Cal", "Day,Half\n1,1\n2,1\n3,2\n4,2\n5,2\n"),
    );
    run(&mut s, "table.import", table("Lands", "Land\nDE\nES\nFR\nIT\n"));
    run(&mut s, "table.import", table("Sales", sales));
    for (from, to) in [("Sales[Day]", "Cal[Day]"), ("Sales[Land]", "Lands[Land]")] {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    let of_days = "FILTER(ALLSELECTED(Cal), Cal[Day] <= MAX(Cal[Day]))";
    let measures = [
        ("Total", "SUM(Sales[Amount])".to_string()),
        ("Running", format!("CALCULATE([Total], {of_days})")),
        (
            "Share",
            "DIVIDE([Total], CALCULATE([Total], ALLSELECTED()))".into(),
        ),
        ("Selected", "CALCULATE([Total], ALLSELECTED())".into()),
        ("Rank", "RANKX(ALLSELECTED(Cal[Day]), [Total])".into()),
        (
            "First",
            "IF(MIN(Cal[Day]) = CALCULATE(MIN(Cal[Day]), ALLSELECTED(Cal)), 1)".into(),
        ),
        ("One", "1".into()),
    ];
    for (name, expression) in &measures {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": expression}),
        );
    }
    let shapes = [
        ("tableEx", ["Values", "Values", "Values"]),
        ("lineChart", ["Category", "Series", "Y"]),
        ("pivotTable", ["Rows", "Rows", "Values"]),
    ];
    let pairs = |d: &Value| -> Vec<(Value, Value)> {
        let rows = d["rows"].as_array().unwrap_or_else(|| panic!("{d}"));
        let mut of: Vec<_> = rows.iter().map(|r| (r[0].clone(), r[1].clone())).collect();
        of.sort_by_key(|p| format!("{p:?}"));
        of
    };
    let want = [(1, "DE"), (1, "IT"), (2, "FR"), (4, "DE")].map(|(d, l)| (json!(d), json!(l)));
    for (kind, roles) in shapes {
        for (name, _) in &measures {
            let shown = format!("[{name}]");
            let mut of = vec![
                (roles[0], "Cal[Day]"),
                (roles[1], "Lands[Land]"),
                (roles[2], shown.as_str()),
            ];
            // (the filter is on a value shown, and on one that is not)
            for both in [true, false] {
                if both && *name != "Total" {
                    // (a line chart with a legend takes one value, and others in its tooltips)
                    of.push((if kind == "lineChart" { "Tooltips" } else { roles[2] }, "[Total]"));
                }
                // (two values beside a legend: a file may hold them, though a new visual does not take them)
                let new = json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 200,
                    "fields": fields(&of), "force": true});
                let v = run(&mut s, "visual.add", new)["visual"].clone();
                let v = v.as_str().unwrap();
                of.truncate(3);
                let filter = json!({"page": "Main", "visual": v, "field": "[Total]", "op": ">", "value": 19});
                run(&mut s, "visual.filter", filter);
                let d = asked(&s, v);
                // (alone, a measure that has a value on the first day shows no other)
                let (rows, members) = match *name == "First" && !both {
                    true => (&want[..2], 1),
                    false => (&want[..], 3),
                };
                assert_eq!(pairs(&d), rows, "{kind} {name} {both}: {d}");
                let days = d["subtotals"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|l| l["rows"] == 1);
                for l in days {
                    assert_eq!(
                        l["data"].as_array().unwrap().len(),
                        members,
                        "{kind} {name} {both}: {d}"
                    );
                }
                run(&mut s, "visual.remove", json!({"page": "Main", "visual": v}));
            }
        }
    }
}

/// Five products over two years; under `Average > 4` one goes, and two of the others have a year of no more than that.
fn sold() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Sold"}));
    let rows = "DATATABLE(\"Name\", STRING, \"Year\", INTEGER, \"Qty\", INTEGER, \"Amount\", INTEGER, {\
                {\"City\", 2024, 6, 110}, {\"City\", 2025, 8, 107}, {\"Road\", 2024, 2, 40}, {\"Road\", 2025, 10, 198}, \
                {\"Lamp\", 2024, 7, 90}, {\"Lamp\", 2025, 7, 64}, {\"Straw\", 2024, 8, 71}, {\"Straw\", 2025, 4, 20}, \
                {\"Bell\", 2024, 3, 60}, {\"Bell\", 2025, 1, 64}})";
    let made = json!({"source_type": "calculated", "expression": rows});
    run(&mut s, "table.add", json!({"name": "T", "partition": made}));
    for (name, e) in [
        ("Average", "AVERAGE(T[Qty])"),
        ("Sold", "SUM(T[Amount])"),
        ("Part", "DIVIDE([Sold], CALCULATE([Sold], ALLSELECTED()))"),
        ("Shade", "IF([Average] > 4, \"#00AA00\")"),
    ] {
        let of = json!({"table": "T", "name": name, "expression": e});
        run(&mut s, "measure.add", of);
    }
    run(&mut s, "report.new", json!({}));
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "Main"}),
    );
    s
}

fn above_four(s: &mut Session, v: &str) {
    let of = json!({"page": "Main", "visual": v, "field": "[Average]", "op": ">", "value": 4});
    run(s, "visual.filter", of);
}

/// The filter of a visual on a measure is part of what `ALLSELECTED()` goes back to, in the rows as in the total: the shares of
/// the groups shown add up to one (Power BI Desktop 2.161.851.0, G1130).
#[test]
fn the_shares_of_a_visual_filtered_by_a_measure_are_of_what_it_shows() {
    let mut s = sold();
    let of = [("Values", "T[Name]"), ("Values", "[Sold]"), ("Values", "[Part]")];
    let v = add(&mut s, "Main", "tableEx", fields(&of));
    above_four(&mut s, &v);
    let d = asked(&s, &v);
    let mut rows = d["rows"].as_array().unwrap().clone();
    rows.sort_by_key(|r| r[0].as_str().map(String::from));
    let want = [("City", 0.31), ("Lamp", 0.22), ("Road", 0.34), ("Straw", 0.13)];
    assert_eq!(rows.len(), want.len(), "{d}");
    for (r, (name, part)) in rows.iter().zip(want) {
        assert!(r[0] == name && close(&r[2], part), "{name} {part}: {r}");
    }
    assert!(
        close(&d["totals"][1], 700.0) && close(&d["totals"][2], 1.0),
        "{}",
        d["totals"]
    );
}

/// In a matrix with columns the filter is on the groups of its rows: each keeps all its cells or none. Not so of a chart with a
/// legend, where it is on each pair (Power BI Desktop 2.161.851.0, G1130).
#[test]
fn a_measure_filter_of_a_matrix_is_on_its_rows() {
    let mut s = sold();
    let of = [("Rows", "T[Name]"), ("Columns", "T[Year]"), ("Values", "[Sold]")];
    let matrix = add(&mut s, "Main", "pivotTable", fields(&of));
    let of = [("Category", "T[Name]"), ("Series", "T[Year]"), ("Y", "[Sold]")];
    let chart = add(&mut s, "Main", "clusteredColumnChart", fields(&of));
    above_four(&mut s, &matrix);
    above_four(&mut s, &chart);
    let d = asked(&s, &matrix);
    assert_eq!(d["rows"].as_array().unwrap().len(), 8, "{d}");
    let level = |rows: u64, columns: u64| {
        let all = d["subtotals"].as_array().unwrap().iter();
        let mut all = all.filter(|l| l["rows"] == rows && l["columns"] == columns);
        all.next().unwrap()["data"].as_array().unwrap().clone()
    };
    assert!(close(&level(0, 0)[0][2], 700.0), "{d}");
    let years: Vec<f64> = level(0, 1).iter().filter_map(|r| r[2].as_f64()).collect();
    assert!(years.contains(&311.0) && years.contains(&389.0), "{years:?}");
    let d = asked(&s, &chart);
    assert_eq!(d["rows"].as_array().unwrap().len(), 6, "{d}");
}

/// Sales by day and country of two tables, two of the pairs without a sale and several of no more than 19.
fn by_two_tables() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Two"}));
    let mut table = |name: &str, e: String| {
        let made = json!({"source_type": "calculated", "expression": e});
        run(&mut s, "table.add", json!({"name": name, "partition": made}));
    };
    let days: Vec<String> = (1..=6).map(|d| format!("{{{d}}}")).collect();
    let days = format!("DATATABLE(\"Day\", INTEGER, {{{}}})", days.join(", "));
    table("Calendar", days);
    let of = "DATATABLE(\"Country\", STRING, {{\"Chad\"}, {\"Mali\"}, {\"Peru\"}})";
    table("Countries", of.into());
    // (the first day: two countries, one of a few; the fourth: none)
    let mut sales = vec!["{1, \"Chad\", 30}".to_string(), "{1, \"Mali\", 5}".into()];
    for d in [2, 3, 5, 6] {
        for (i, c) in ["Chad", "Mali", "Peru"].iter().enumerate() {
            sales.push(format!("{{{d}, \"{c}\", {}}}", (d * 7 + i * 13) % 40 + 4));
        }
    }
    let of = "\"Day\", INTEGER, \"Country\", STRING, \"Amount\", INTEGER";
    table("Sales", format!("DATATABLE({of}, {{{}}})", sales.join(", ")));
    for (column, to) in [("Day", "Calendar[Day]"), ("Country", "Countries[Country]")] {
        let of = json!({"from": format!("Sales[{column}]"), "to": to});
        run(&mut s, "relationship.add", of);
    }
    for (name, e) in [("Total", "SUM(Sales[Amount])")].iter().chain(&BACK) {
        let of = json!({"table": "Sales", "name": name, "expression": e});
        run(&mut s, "measure.add", of);
    }
    run(&mut s, "report.new", json!({}));
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "page.rename",
        json!({"page": first, "display_name": "Main"}),
    );
    s
}

/// Measures that go back to what the visual is filtered by.
const BACK: [(&str, &str); 7] = [
    (
        "First",
        "IF(MIN(Calendar[Day]) = CALCULATE(MIN(Calendar[Day]), ALLSELECTED(Calendar)), 1)",
    ),
    ("Last", "CALCULATE(MAX(Calendar[Day]), ALLSELECTED(Calendar))"),
    ("Share", "DIVIDE([Total], CALCULATE([Total], ALLSELECTED()))"),
    ("Of days", "CALCULATE([Total], ALLSELECTED(Calendar))"),
    (
        "Of countries",
        "CALCULATE([Total], ALLSELECTED(Countries[Country]))",
    ),
    ("Rank", "RANKX(ALLSELECTED(Countries[Country]), [Total])"),
    ("Countries shown", "COUNTROWS(ALLSELECTED(Countries))"),
];

/// A visual filtered by a measure, over columns of two tables, shows the groups the filter keeps and no other, whatever goes back
/// to them by `ALLSELECTED`: a measure with a value where the filter's has none brought two of them back (G1328). The figures
/// are those of the query that Power BI writes for the visual.
#[test]
fn a_group_left_out_by_a_measure_filter_stays_out_beside_allselected() {
    let mut s = by_two_tables();
    let kinds = [
        ("tableEx", ["Values", "Values", "Values"]),
        ("lineChart", ["Category", "Series", "Y"]),
    ];
    let mut wrong = Vec::new();
    for (kind, [a, b, y]) in kinds {
        for (name, _) in BACK {
            let measure = format!("[{name}]");
            // (a chart with a legend has one value: the filter's is hidden)
            let mut of = vec![
                (a, "Calendar[Day]"),
                (b, "Countries[Country]"),
                (y, measure.as_str()),
            ];
            let table = kind == "tableEx";
            if table {
                of.insert(2, (y, "[Total]"));
            }
            let total = if table { "\"t\", [Total], " } else { "" };
            let v = add(&mut s, "Main", kind, fields(&of));
            let by = json!({"page": "Main", "visual": v, "field": "[Total]", "op": ">", "value": 19});
            run(&mut s, "visual.filter", by);
            let query = format!(
                "DEFINE VAR Kept = FILTER(KEEPFILTERS(SUMMARIZECOLUMNS(Calendar[Day], Countries[Country], \"t\", [Total])), [t] > 19)\n\
                 EVALUATE SUMMARIZECOLUMNS(Calendar[Day], Countries[Country], Kept, {total}\"x\", {measure})"
            );
            let q = run(&mut s, "dax.evaluate", json!({"query": query}));
            let sorted = |rows: &Value| {
                // (a query's row names its values, a visual's has them in order)
                let values = |r: &Value| match r {
                    Value::Object(o) => Value::Array(o.values().cloned().collect()).to_string(),
                    r => r.to_string(),
                };
                let mut rows: Vec<String> = rows.as_array().unwrap().iter().map(values).collect();
                rows.sort();
                rows
            };
            let want = sorted(&q["results"][0]["rows"]);
            let d = asked(&s, &v);
            let got = sorted(&d["rows"]);
            assert!(!want.is_empty() && want.len() < 14, "{q}");
            if got != want {
                wrong.push(format!("{kind} {name}:\n  {got:?}\n  {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A measure that only formats a list of columns neither adds a row nor takes one out (Power BI Desktop 2.161.851.0, G986).
#[test]
fn a_measure_that_formats_a_list_changes_none_of_its_rows() {
    let mut s = sold();
    let more = "DATATABLE(\"Name\", STRING, \"Kind\", STRING, {{\"City\", \"Bikes\"}, {\"Road\", \"Bikes\"}, {\"Bell\", \"Parts\"}, {\"Sock\", \"Wool\"}})";
    let made = json!({"source_type": "calculated", "expression": more});
    run(&mut s, "table.add", json!({"name": "N", "partition": made}));
    run(
        &mut s,
        "relationship.add",
        json!({"from": "T[Name]", "to": "N[Name]"}),
    );
    for of in [&["N[Kind]", "T[Year]"][..], &["N[Name]"], &["N[Kind]", "N[Name]"]] {
        let by: Vec<(&str, &str)> = of.iter().map(|c| ("Values", *c)).collect();
        let v = add(&mut s, "Main", "tableEx", fields(&by));
        let rows = |s: &Session| {
            let d = asked(s, &v);
            let rows = d["rows"].as_array().unwrap_or_else(|| panic!("{d}")).iter();
            let mut rows: Vec<String> = rows
                .map(|r| {
                    let cells = r.as_array().unwrap().iter();
                    let shown = |c: &Value| c.get("value").unwrap_or(c).to_string();
                    cells.map(shown).collect::<Vec<_>>().join(", ")
                })
                .collect();
            rows.sort();
            rows
        };
        let plain = rows(&s);
        run(
            &mut s,
            "visual.conditional",
            json!({"page": "Main", "visual": v, "target": "background", "series": of[0],
                   "rule": {"field_value": {"field": "[Shade]"}}}),
        );
        assert_eq!(rows(&s), plain, "{of:?}");
    }
}

/// The visuals that a slicer filters by its first item do not show every item's rows when that item is not known.
#[test]
fn a_first_item_not_found_leaves_no_figure_of_every_item() {
    let mut s = named(400);
    let slicer = add(
        &mut s,
        "Main",
        "slicer",
        fields(&[("Values", "Product[Category]")]),
    );
    // (a list that takes a measure to make)
    let some = json!({"page": "Main", "visual": slicer, "field": "[Units]", "op": ">", "value": 1});
    run(&mut s, "visual.filter", some);
    let card = add(&mut s, "Main", "card", fields(&[("Values", "[Units]")]));
    let strict = json!({"properties": {"strictSingleSelect": {"expr": {"Literal": {"Value": "true"}}}}});
    let p = &mut s.report.as_mut().unwrap().pages[0];
    let v = p.visuals.iter_mut().find(|v| v.name == slicer).unwrap();
    v.visual_extra
        .insert("objects".into(), json!({"selection": [strict]}));
    let of = |snap: &Value| {
        let all = snap["report"]["pages"][0]["visuals"].as_array().unwrap().clone();
        all.into_iter().find(|x| x["name"] == card).unwrap()["data"].clone()
    };
    let report = s.report.clone().unwrap();
    let whole = of(&s.snapshot());
    assert_eq!(whole["status"], "ok", "{whole}");
    s.preview.answers.clear();
    refuse_after(Some((0, refusals()[0].clone())));
    let shown = crate::interact::effective_shown(&s, &s.interactions, &report);
    refuse_after(None);
    let shown = shown.expect("the report as its reader sees it");
    let page = &shown.data.pages[0];
    let v = page.visuals.iter().find(|v| v.name == card).unwrap();
    let applied = super::filters::collect(&shown.data, page, v, 0.0);
    let why = applied.unknown.clone().unwrap_or_default();
    assert!(
        why.contains("Product[Category]") && general::timed_out(&why),
        "{why}"
    );
    let slicer = page.visuals.iter().find(|v| v.name == slicer).unwrap();
    assert!(
        super::filters::collect(&shown.data, page, slicer, 0.0)
            .unknown
            .is_none()
    );
    // nothing of it is in the session's report
    assert_eq!(s.report.as_ref(), Some(&report));
}

/// A title that a measure writes, not computed in time.
#[test]
fn a_conditional_title_not_computed_is_said() {
    let mut s = named(100);
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Caption", "expression": "\"Units: \" & [Units]"}),
    );
    let v = add(
        &mut s,
        "Main",
        "clusteredColumnChart",
        fields(&[("Category", "Product[Category]"), ("Y", "[Units]")]),
    );
    run(
        &mut s,
        "visual.conditional",
        json!({"page": "Main", "visual": v, "conditional": [
            {"target": "title_text", "rule": {"field_value": {"field": "[Caption]"}}}]}),
    );
    let whole = asked(&s, &v);
    assert!(
        whole["visual_styles"].is_object() && whole["cut_short"].is_null(),
        "{whole}"
    );
    refuse_after(Some((1, refusals()[0].clone())));
    let got = asked(&s, &v);
    refuse_after(None);
    assert_eq!(got["rows"], whole["rows"]);
    assert_eq!(got["cut_short"][0]["what"], "formatting", "{got}");
    let (texts, note) = drawn(&s.snapshot(), &v, &got);
    assert!(
        texts.join(" ").contains("Conditional formatting not applied"),
        "{texts:?}"
    );
    assert!(note.contains(general::TIME_CAP), "{note}");
}

/// The sparklines of a table have the points of all its rows, past a thousand; one whose points were not all read is
/// not drawn as if it had fewer.
#[test]
fn sparklines_read_the_points_of_every_row() {
    let mut s = named(6000);
    let v = add(
        &mut s,
        "Main",
        "tableEx",
        fields(&[
            ("Values", "Sales[Product]"),
            ("Values", "Sales[Region]"),
            ("Values", "[Units]"),
        ]),
    );
    let spark = json!({"page": "Main", "visual": v, "y": "[Units]", "x": "Sales[Day]"});
    run(&mut s, "visual.add_sparkline", spark);
    let of = |s: &Session| {
        let limits = crate::SnapshotLimits {
            data_budget_ms: 60_000,
            ..Default::default()
        };
        s.preview.answers.clear();
        let snap = s.snapshot_with(&limits);
        let all = snap["report"]["pages"][0]["visuals"].as_array().unwrap().clone();
        let d = all.into_iter().find(|x| x["name"] == v).unwrap()["data"].clone();
        let rows = d["rows"].as_array().unwrap().iter();
        let cells: Vec<Value> = rows
            .map(|r| r.as_array().unwrap().last().unwrap().clone())
            .collect();
        (d["cut_short"].clone(), cells)
    };
    let (said, whole) = of(&s);
    let points: usize = whole
        .iter()
        .map(|c| c["sparkline"].as_array().map_or(0, Vec::len))
        .sum();
    assert!(said.is_null() && points > 1000, "{said} {points}");
    super::sparks::FEWER.set(Some(0));
    let (said, part) = of(&s);
    super::sparks::FEWER.set(None);
    assert_eq!(said[0]["what"], "sparklines");
    let mut read = 0;
    for (p, w) in part.iter().zip(&whole) {
        match p["missing"] == true {
            true => assert!(w["sparkline"].is_array()),
            false => {
                assert_eq!(p, w);
                read += 1;
            }
        }
    }
    assert!(read > 0 && read < whole.len(), "{read}");
}
