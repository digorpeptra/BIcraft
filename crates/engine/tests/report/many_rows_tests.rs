//! A click on a mark of any number of rows filters the page by all of them (G547), Include, Exclude and
//! See records take all of them too, and a mark drawn before a change is refused rather than taken for
//! other rows. Synthetic data only.

use bicraft_engine::Session;
use bicraft_render::hits::HitAction;
use bicraft_render::{FontBook, RenderOptions};
use serde_json::{Value, json};

const ROWS: usize = 9_000;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

/// 9,000 rows of numbers from 0 to 8,999, one name each, a kind out of three; a histogram and the count of
/// the rows beside it.
fn session() -> (Session, String, String) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Many"}));
    let m = format!(
        "let S = Table.FromRows(List.Transform({{0..{}}}, each {{_, \"Name \" & Text.From(_), Text.From(Number.Mod(_, 3))}}), type table [N = Int64.Type, Name = text, Kind = text]) in S",
        ROWS - 1
    );
    run(&mut s, "table.import", json!({"name": "T", "m": m}));
    for (name, e) in [("Rows", "COUNTROWS(T)"), ("Sum", "SUM(T[N])")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "T", "name": name, "expression": e}),
        );
    }
    run(&mut s, "report.new", json!({}));
    let p = page(&s);
    let mut add = |kind: &str, x: i64, fields: Value| -> String {
        run(
            &mut s,
            "visual.add",
            json!({"page": p, "visual_type": kind, "x": x, "y": 10, "width": 500, "height": 300, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let bins = add(
        "bicraftHistogram",
        10,
        json!([{"role": "values", "field": "T[N]"}, {"role": "frequency", "field": "[Rows]"}]),
    );
    let table = add(
        "tableEx",
        600,
        json!([{"role": "Values", "field": "T[Kind]"}, {"role": "Values", "field": "[Rows]"}, {"role": "Values", "field": "[Sum]"}]),
    );
    (s, bins, table)
}

fn visual(s: &Session, name: &str) -> Value {
    s.snapshot()["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == name)
        .unwrap()
        .clone()
}

/// The clicks of a visual's marks that stand for several points, each once.
fn clicks(s: &Session, v: &str) -> Vec<Value> {
    let mut out = every_click(s, v);
    out.retain(|a| !a["points"].is_null());
    out
}

/// The clicks of a visual's marks, each once.
fn every_click(s: &Session, v: &str) -> Vec<Value> {
    let snap = s.snapshot();
    let options = RenderOptions {
        system_fonts: false,
        hits: true,
        ..RenderOptions::default()
    };
    let assets = std::collections::HashMap::<String, Vec<u8>>::new();
    let img = bicraft_render::render_page(&snap, 0, &assets, &FontBook::bundled_only(), &options).unwrap();
    let mut out: Vec<Value> = Vec::new();
    for h in img.hits.iter().filter(|h| h.visual == v) {
        if let HitAction::Send { action, .. } = &h.action
            && action["action"] == "select"
            && !action["point"].is_null()
            && !out.contains(&**action)
        {
            out.push(Value::clone(action));
        }
    }
    out
}

/// (rows, sum of N) of the table beside.
fn shown(s: &Session, table: &str) -> (i64, i64) {
    let d = visual(s, table)["data"].clone();
    d["rows"].as_array().unwrap().iter().fold((0, 0), |(n, x), r| {
        (n + r[1].as_i64().unwrap(), x + r[2].as_i64().unwrap())
    })
}

#[test]
fn a_click_filters_by_every_row_of_the_mark() {
    let (mut s, bins, table) = session();
    let marks = clicks(&s, &bins);
    assert!(marks.len() > 3, "{}", marks.len());
    let (mut n, mut sum) = (0, 0);
    for a in &marks {
        // (a server takes 64 KiB)
        assert!(a.to_string().len() < 16 * 1024);
        run(&mut s, "view.interact", a.clone());
        let selected = visual(&s, &bins)["interaction"]["selected"].clone();
        let of = shown(&s, &table);
        assert!(of.0 > 200 && selected["rows"].as_array().unwrap().len() as i64 == of.0);
        (n, sum) = (n + of.0, sum + of.1);
    }
    let all = ROWS as i64;
    assert_eq!(
        (n, sum),
        (all, all * (all - 1) / 2),
        "the bins hold every row, once"
    );
    // Ctrl adds a whole mark, and takes it away
    let with = |a: &Value| {
        let mut a = a.clone();
        a["ctrl"] = json!(true);
        a
    };
    let last = shown(&s, &table);
    run(&mut s, "view.interact", with(&marks[0]));
    let both = shown(&s, &table);
    assert!(both.0 > last.0);
    run(&mut s, "view.interact", with(&marks[0]));
    assert_eq!(shown(&s, &table), last);
    // the same mark again clears
    run(&mut s, "view.interact", marks[marks.len() - 1].clone());
    assert_eq!(shown(&s, &table).0, all);
}

#[test]
fn records_and_exclusions_take_every_row_of_the_mark() {
    let (mut s, bins, table) = session();
    let a = clicks(&s, &bins)[0].clone();
    run(&mut s, "view.interact", a.clone());
    let of = shown(&s, &table).0;
    assert!(of > 200);
    run(&mut s, "view.interact", json!({"action": "reset"}));
    let p = page(&s);
    let mark = json!({"page": p, "visual": bins, "point": a["point"], "points": a["points"]});
    let mut asked = mark.clone();
    asked["limit"] = json!(10_000);
    let r = run(&mut s, "visual.records", asked);
    assert_eq!(r["rows"].as_array().unwrap().len() as i64, of);
    assert_eq!(r["points"], of);
    let r = run(&mut s, "visual.exclude", mark);
    assert_eq!(r["points"], of);
    let left = visual(&s, &bins)["data"]["rows"].as_array().unwrap().len();
    assert_eq!(left as i64, ROWS as i64 - of);
}

#[test]
fn a_mark_drawn_before_a_change_is_refused() {
    let (mut s, bins, table) = session();
    let a = clicks(&s, &bins)[1].clone();
    let p = page(&s);
    run(
        &mut s,
        "visual.filter",
        json!({"page": p, "visual": bins, "field": "T[N]", "op": "<", "value": 5000}),
    );
    let e = s.execute("view.interact", &a).unwrap_err();
    assert!(e.to_string().contains("changed"), "{e}");
    assert_eq!(shown(&s, &table).0, ROWS as i64);
}

/// A day of the calendar that several moments give is chosen with all of them, and See records of a mark
/// follows the measure it shows, not the first of the visual.
#[test]
fn a_day_has_all_its_hours_and_a_mark_its_measure() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Hours"}));
    let hours = "#table(type table [At = datetime, Amount = Int64.Type], {\
                 {#datetime(2025, 1, 3, 8, 0, 0), 1}, {#datetime(2025, 1, 3, 17, 30, 0), 20}, {#datetime(2025, 1, 4, 9, 0, 0), 300}})";
    run(&mut s, "table.import", json!({"name": "Sales", "m": hours}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Returns", "m": "#table(type table [Lost = Int64.Type], {{7}, {8}})"}),
    );
    for (t, name, e) in [
        ("Sales", "Total", "SUM(Sales[Amount])"),
        ("Returns", "Lost items", "SUM(Returns[Lost])"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": t, "name": name, "expression": e}),
        );
    }
    run(&mut s, "report.new", json!({}));
    let p = page(&s);
    let mut add = |kind: &str, x: i64, fields: Value| -> String {
        let at = json!({"page": p, "visual_type": kind, "x": x, "y": 10, "width": 400, "height": 300, "fields": fields});
        run(&mut s, "visual.add", at)["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let days = add(
        "bicraftCalendarHeatmap",
        0,
        json!([{"role": "date", "field": "Sales[At]"}, {"role": "value", "field": "[Total]"}]),
    );
    let card = add("card", 410, json!([{"role": "Values", "field": "[Total]"}]));
    let steps = add(
        "bicraftWaterfallPlus",
        820,
        json!([{"role": "category", "field": "Sales[At]"}, {"role": "values", "field": "[Total]"}, {"role": "values", "field": "[Lost items]"}]),
    );
    run(
        &mut s,
        "visual.format",
        json!({"page": p, "visual": steps, "objects": [{"object": "waterfall", "property": "breakdown", "value": true}]}),
    );
    let day = clicks(&s, &days);
    assert_eq!(day.len(), 1, "one day of two moments: {day:?}");
    run(&mut s, "view.interact", day[0].clone());
    assert_eq!(visual(&s, &card)["data"]["rows"], json!([[21]]));
    run(&mut s, "view.interact", json!({"action": "reset"}));

    let lost = every_click(&s, &steps);
    let tables: std::collections::BTreeSet<String> = lost
        .iter()
        .map(|a| {
            let r = run(
                &mut s,
                "visual.records",
                json!({"page": p, "visual": steps, "point": a["point"], "measure": a["measure"]}),
            );
            r["table"].as_str().unwrap().to_string()
        })
        .collect();
    assert_eq!(tables.into_iter().collect::<Vec<_>>(), ["Returns", "Sales"]);
}
