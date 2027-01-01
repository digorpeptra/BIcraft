//! The secondary value axis of line and clustered column combo charts against the ticks Power BI
//! Desktop 2.161.851.0 drew (`tests/desktop/combo_secondary_g196.json`, docs/dev/render.md
//! "The secondary value axis", gap G196): each recorded line range at each visual height, before
//! and after a column chart's click highlights part of the line values.

use std::collections::HashMap;

use serde_json::{Value, json};

use bicraft_engine::Session;

fn corpus() -> Value {
    serde_json::from_str(include_str!("../desktop/combo_secondary_g196.json")).unwrap()
}

fn run(s: &mut Session, id: &str, params: &Value) -> Value {
    s.execute(id, params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn lit(v: &Value) -> String {
    v.as_f64().map_or_else(|| "null".to_string(), |x| x.to_string())
}

fn numbers(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect()
}

const CATS: [&str; 4] = ["A", "B", "C", "D"];

/// One combo's place: the page it is on, its box and what Desktop drew on it.
struct Placed {
    page: usize,
    what: String,
    x: f32,
    y: f32,
    h: f32,
    want: Vec<f64>,
}

fn combo(name: &str, x: f32, y: f32, w: f32, h: f32, table: &str, k: &str) -> Value {
    json!({"name": name, "type": "lineClusteredColumnComboChart", "x": x, "y": y, "width": w, "height": h,
        "fields": [{"role": "Category", "field": format!("{table}[Cat]")}, {"role": "Y", "field": format!("[C{k}]")},
            {"role": "Y2", "field": format!("[L{k}]")}]})
}

fn add_table(s: &mut Session, name: &str, cols: &[(&str, &str, &str)], rows: &[String]) {
    let ty: Vec<String> = cols.iter().map(|(n, m, _)| format!("{n} = {m}")).collect();
    let expression = format!("#table(type table [{}], {{{}}})", ty.join(", "), rows.join(", "));
    run(
        s,
        "table.add",
        &json!({"name": name, "partition": {"source_type": "m", "expression": expression}}),
    );
    for (n, _, t) in cols {
        run(
            s,
            "column.add",
            &json!({"table": name, "name": n, "data_type": t}),
        );
    }
}

fn measures(s: &mut Session, table: &str, k: &str) {
    for m in ["C", "L"] {
        run(
            s,
            "measure.add",
            &json!({"table": table, "name": format!("{m}{k}"),
                "expression": format!("CALCULATE(SUM({table}[{m}]), {table}[Case] = \"{k}\")")}),
        );
    }
}

/// What `built` returns: the session, the combos placed, the clicks to make and the combos
/// placed under a highlight.
type Built = (Session, Vec<Placed>, Vec<(usize, String)>, Vec<Placed>);

/// The report of the corpus: every checked case at every checked height, four combos to a row,
/// and the highlighted cases after a column chart of Region at 220 and 420 px.
fn built(c: &Value) -> Built {
    let mut s = Session::new();
    run(&mut s, "model.new", &json!({"name": "Combo"}));
    let width = c["width"].as_f64().unwrap() as f32;
    let cols = numbers(&c["columns"]);
    let cases: Vec<&Value> = c["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x.get("left").is_none())
        .collect();
    let num = |int: bool| if int { "Int64.Type" } else { "number" };
    let dt = |int: bool| if int { "int64" } else { "double" };
    for int in [false, true] {
        let table = if int { "I" } else { "D" };
        let mut rows = Vec::new();
        for (i, x) in cases.iter().enumerate() {
            if x["int"].as_bool() != Some(int) {
                continue;
            }
            for (j, cat) in CATS.iter().enumerate() {
                rows.push(format!(
                    "{{\"k{i}\", \"{cat}\", {}, {}}}",
                    cols[j],
                    lit(&x["values"][j])
                ));
            }
        }
        let spec = [
            ("Case", "text", "string"),
            ("Cat", "text", "string"),
            ("C", num(int), dt(int)),
            ("L", num(int), dt(int)),
        ];
        add_table(&mut s, table, &spec, &rows);
    }
    for (i, x) in cases.iter().enumerate() {
        let table = if x["int"].as_bool() == Some(true) {
            "I"
        } else {
            "D"
        };
        measures(&mut s, table, &format!("k{i}"));
    }
    // highlighted cases: R1's and R2's parts of each line value under a Region table
    let hl = &c["highlighted"];
    let hcases = hl["cases"].as_array().unwrap();
    let parts = [
        ("R1", numbers(&hl["columns_r1"]), "highlighted"),
        ("R2", numbers(&hl["columns_r2"]), "rest"),
    ];
    for int in [false, true] {
        let table = if int { "HI" } else { "HD" };
        let mut rows = Vec::new();
        for (i, x) in hcases.iter().enumerate() {
            if x["int"].as_bool() != Some(int) {
                continue;
            }
            for (j, cat) in CATS.iter().enumerate() {
                for (region, cc, key) in &parts {
                    rows.push(format!(
                        "{{\"h{i}\", \"{region}\", \"{cat}\", {}, {}}}",
                        cc[j],
                        lit(&x[*key][j])
                    ));
                }
            }
        }
        let spec = [
            ("Case", "text", "string"),
            ("Region", "text", "string"),
            ("Cat", "text", "string"),
            ("C", num(int), dt(int)),
            ("L", num(int), dt(int)),
        ];
        add_table(&mut s, table, &spec, &rows);
    }
    add_table(
        &mut s,
        "Reg",
        &[("Region", "text", "string")],
        &["{\"R1\"}".into(), "{\"R2\"}".into()],
    );
    for t in ["HD", "HI"] {
        run(
            &mut s,
            "relationship.add",
            &json!({"from": format!("{t}[Region]"), "to": "Reg[Region]"}),
        );
    }
    run(
        &mut s,
        "measure.add",
        &json!({"table": "HD", "name": "RegTotal", "expression": "SUM(HD[C]) + SUM(HI[C])"}),
    );
    for (i, x) in hcases.iter().enumerate() {
        let table = if x["int"].as_bool() == Some(true) {
            "HI"
        } else {
            "HD"
        };
        measures(&mut s, table, &format!("h{i}"));
    }
    run(&mut s, "report.new", &json!({}));
    let mut pages = Vec::new();
    let mut placed = Vec::new();
    for h in c["checked_heights"].as_array().unwrap() {
        let hs = h.to_string();
        let h = h.as_f64().unwrap() as f32;
        let per = (710.0 / (h + 10.0)).floor().max(1.0) as usize * 4;
        let todo: Vec<(usize, &Value)> = cases
            .iter()
            .enumerate()
            .filter_map(|(i, x)| x["desktop"].get(&hs).map(|w| (i, w)))
            .collect();
        for chunk in todo.chunks(per) {
            let mut vis = Vec::new();
            for (slot, (i, want)) in chunk.iter().enumerate() {
                let (x, y) = (
                    10.0 + (slot % 4) as f32 * 315.0,
                    10.0 + (slot / 4) as f32 * (h + 10.0),
                );
                let table = if cases[*i]["int"].as_bool() == Some(true) {
                    "I"
                } else {
                    "D"
                };
                vis.push(combo(
                    &format!("v{hs}k{i}"),
                    x,
                    y,
                    width,
                    h,
                    table,
                    &format!("k{i}"),
                ));
                placed.push(Placed {
                    page: pages.len(),
                    what: format!("{} at {hs} px", cases[*i]["values"]),
                    x,
                    y,
                    h,
                    want: numbers(want),
                });
            }
            let n = format!("P{}", pages.len());
            pages.push(json!({"name": n, "display_name": n, "width": 1280, "height": 720, "visuals": vis}));
        }
    }
    let mut clicks = Vec::new();
    let mut lit_up = Vec::new();
    for h in [220.0f32, 420.0] {
        let hs = h.to_string();
        let per = if h < 300.0 { 7 } else { 3 };
        let all: Vec<usize> = (0..hcases.len()).collect();
        for chunk in all.chunks(per) {
            let col = format!("col{hs}_{}", pages.len());
            let mut vis = vec![
                json!({"name": col, "type": "clusteredColumnChart", "x": 10, "y": 10, "width": width,
                "height": h, "fields": [{"role": "Category", "field": "Reg[Region]"}, {"role": "Y", "field": "[RegTotal]"}]}),
            ];
            for (n, i) in chunk.iter().enumerate() {
                let slot = n + 1;
                let (x, y) = (
                    10.0 + (slot % 4) as f32 * 315.0,
                    10.0 + (slot / 4) as f32 * (h + 10.0),
                );
                let x_ = &hcases[*i];
                let table = if x_["int"].as_bool() == Some(true) {
                    "HI"
                } else {
                    "HD"
                };
                vis.push(combo(
                    &format!("y{hs}h{i}"),
                    x,
                    y,
                    width,
                    h,
                    table,
                    &format!("h{i}"),
                ));
                let what = format!(
                    "{} of {} + {} at {hs} px",
                    x_["highlighted"], x_["highlighted"], x_["rest"]
                );
                lit_up.push(Placed {
                    page: pages.len(),
                    what: format!("highlighted {what}"),
                    x,
                    y,
                    h,
                    want: numbers(&x_["desktop"][&hs]),
                });
                if x_.get("plain_left").is_none() {
                    placed.push(Placed {
                        page: pages.len(),
                        what: format!("before the click {what}"),
                        x,
                        y,
                        h,
                        want: numbers(&x_["desktop_plain"][&hs]),
                    });
                }
            }
            clicks.push((pages.len(), col));
            let n = format!("H{}", pages.len());
            pages.push(json!({"name": n, "display_name": n, "width": 1280, "height": 720, "visuals": vis}));
        }
    }
    run(
        &mut s,
        "report.apply",
        &json!({"prune": "all", "spec": {"active_page": pages[0]["name"], "pages": pages}}),
    );
    run(&mut s, "model.set", &json!({"culture": c["ui_culture"]}));
    (s, placed, clicks, lit_up)
}

fn drawn(s: &Session, page: usize) -> bicraft_render::PageImage {
    let fonts = bicraft_render::FontBook::bundled_only();
    let o = bicraft_render::RenderOptions {
        system_fonts: false,
        raw: true,
        text_dump: true,
        culture: Some("fr-FR".into()),
        ..bicraft_render::RenderOptions::default()
    };
    bicraft_render::render_page(
        &s.snapshot(),
        page,
        &HashMap::<String, Vec<u8>>::new(),
        &fonts,
        &o,
    )
    .unwrap()
}

/// A tick text read as a number: French decimals, grouped thousands, K and M units.
fn tick_value(t: &str) -> Option<f64> {
    let mut t: String = t
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}'))
        .map(|c| match c {
            ',' => '.',
            '\u{2212}' => '-',
            c => c,
        })
        .collect();
    let mut unit = 1.0;
    for (suffix, u) in [("K", 1e3), ("M", 1e6), ("Md", 1e9)] {
        if let Some(x) = t.strip_suffix(suffix) {
            t = x.to_string();
            unit = u;
        }
    }
    t.parse::<f64>().ok().map(|x| x * unit)
}

/// The secondary ticks a combo drew: the numbers in the right half of its box, low to high.
fn right_ticks(img: &bicraft_render::PageImage, p: &Placed, width: f32) -> Vec<f64> {
    let mut v: Vec<f64> = img
        .texts
        .iter()
        .filter(|t| t.x + t.w / 2.0 > p.x + width / 2.0 && t.x < p.x + width)
        .filter(|t| t.y >= p.y && t.y < p.y + p.h)
        .filter_map(|t| tick_value(&t.text))
        .collect();
    v.sort_by(f64::total_cmp);
    v
}

fn same(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| (x - y).abs() <= 1e-9 * x.abs().max(1.0))
}

#[test]
fn combo_secondary_axes_tick_as_desktop_drew_them() {
    let c = corpus();
    let width = c["width"].as_f64().unwrap() as f32;
    let (mut s, placed, clicks, lit_up) = built(&c);
    let mut wrong = Vec::new();
    let mut checked = 0;
    let mut images: HashMap<usize, bicraft_render::PageImage> = HashMap::new();
    for p in &placed {
        let img = images.entry(p.page).or_insert_with(|| drawn(&s, p.page));
        let got = right_ticks(img, p, width);
        checked += 1;
        if !same(&got, &p.want) {
            wrong.push(format!("{}: drew {got:?}, Desktop {:?}", p.what, p.want));
        }
    }
    for (page, col) in &clicks {
        let name = format!("H{page}");
        run(&mut s, "view.interact", &json!({"action": "reset"}));
        run(
            &mut s,
            "view.interact",
            &json!({"action": "select", "page": name, "visual": col, "point": [{"c": 0, "v": "R1"}]}),
        );
        let img = drawn(&s, *page);
        for p in lit_up.iter().filter(|p| p.page == *page) {
            let got = right_ticks(&img, p, width);
            checked += 1;
            if !same(&got, &p.want) {
                wrong.push(format!("{}: drew {got:?}, Desktop {:?}", p.what, p.want));
            }
        }
    }
    assert!(checked > 200, "{checked} axes checked");
    assert!(
        wrong.is_empty(),
        "{} of {checked} axes differ:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}
