//! The pictures of the user guide (docs/images/guide/): the window brought to what each page of the guide
//! makes, from the same files (docs/guide/data/), and checked by its labels. With
//! `BICRAFT_GUIDE_PICTURES=DIR` each is drawn there, in software, 1240 × 760 points at scale 1, which is how the
//! pictures of the guide are made again (docs/dev/interface.md "Tests of the interface").
//! Role: draw window (guide)

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, right_click, steps, wait};
use super::harness;
use crate::App;
use crate::actions::Call;
use crate::app::{Tab, Then};
use crate::registry::Tab as RTab;
use crate::shell::Caps;
use crate::tempdir::TempDir;

const SIZE: (f32, f32) = (1240.0, 760.0);

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn data(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/guide/data")
        .join(file)
}

/// The tables `names` of a file of the guide, loaded in a new model.
fn load(model: &str, file: &str, names: &[&str]) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": model}));
    let found = run(&mut s, "source.navigate", json!({"path": data(file)}));
    let tables: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(i, n)| json!({"name": n, "m": found["items"][i]["m"]}))
        .collect();
    run(
        &mut s,
        "source.load",
        json!({"tables": tables, "data_root": found["data_root"]}),
    );
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn add(s: &mut Session, page: &str, kind: &str, at: [u32; 4], fields: Value) {
    let [x, y, w, h] = at;
    run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": kind, "x": x, "y": y, "width": w, "height": h, "fields": fields}),
    );
}

fn saved(mut s: Session) -> Session {
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The report of the page "Make your first report".
fn shop() -> Session {
    let mut s = load("Shop", "orders.csv", &["orders"]);
    run(
        &mut s,
        "measure.add",
        json!({"table": "orders", "name": "Sales", "expression": "SUM(orders[Amount])", "format_string": "#,0"}),
    );
    run(&mut s, "report.new", json!({}));
    let p = page(&s);
    let sales = json!({"role": "Y", "field": "[Sales]"});
    add(
        &mut s,
        &p,
        "card",
        [20, 20, 300, 180],
        json!([{"role": "Values", "field": "[Sales]"}]),
    );
    add(
        &mut s,
        &p,
        "clusteredColumnChart",
        [340, 20, 920, 680],
        json!([{"role": "Category", "field": "orders[Product]"}, sales]),
    );
    add(
        &mut s,
        &p,
        "slicer",
        [20, 220, 300, 480],
        json!([{"role": "Values", "field": "orders[Store]"}]),
    );
    saved(s)
}

/// That of the workbook, then with the date table and the measures of the two next pages.
fn stores(more: bool) -> Session {
    let mut s = load("Stores", "shop.xlsx", &["Orders", "Products", "Stores"]);
    if more {
        run(
            &mut s,
            "model.add_date_table",
            json!({"auto": true, "relate_to": ["Orders[Date]"]}),
        );
        for (name, expression, format) in [
            ("Sales", "SUM(Orders[Amount])", "#,0"),
            ("Sales YTD", "TOTALYTD([Sales], 'Date'[Date])", "#,0"),
            (
                "Margin %",
                "DIVIDE([Sales] - SUM(Orders[Cost]), [Sales])",
                "0.00%",
            ),
        ] {
            run(
                &mut s,
                "measure.add",
                json!({"table": "Orders", "name": name, "expression": expression, "format_string": format}),
            );
        }
    }
    run(&mut s, "report.new", json!({}));
    let p = page(&s);
    let cross = json!([{"role": "Rows", "field": "Products[Category]"}, {"role": "Columns", "field": "Stores[Region]"},
                       {"role": "Values", "field": "Sum(Orders[Amount])"}]);
    add(&mut s, &p, "pivotTable", [20, 20, 400, 300], cross);
    if more {
        let line = json!([{"role": "Category", "field": "Date[Month Year]"}, {"role": "Y", "field": "[Sales]"},
                          {"role": "Y", "field": "[Sales YTD]"}]);
        add(&mut s, &p, "lineChart", [440, 20, 820, 680], line);
    }
    saved(s)
}

fn open(name: &str, make: impl Fn() -> Session + 'static) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new(name));
    let mut h = harness(app, SIZE);
    wait(&mut h, "the page drawn", |h| h.state().shown.is_some());
    steps(&mut h, 4);
    h
}

fn command(h: &mut Harness<'_, App>, id: &'static str, params: Value) {
    h.state_mut().run(Call { id, params }, Then::Nothing);
    steps(h, 6);
}

/// The window as it is, drawn; kept in the folder asked for.
fn picture(h: &mut Harness<'_, App>, name: &str) {
    let mut o = crate::offscreen::Offscreen::new(egui::vec2(SIZE.0, SIZE.1), 1.0).unwrap();
    // (the fonts and the theme go to the context they are drawn in)
    h.state_mut().fonts = false;
    h.state_mut().applied = None;
    h.state_mut().texture = None;
    h.state_mut().shown = None;
    let mut out = o.frame(h.state_mut());
    for _ in 0..8 {
        out = o.frame(h.state_mut());
    }
    let img = o.draw(&out).unwrap();
    let rgba: Vec<u8> = img.pixels().iter().flat_map(egui::Color32::to_array).collect();
    let size = tiny_skia::IntSize::from_wh(SIZE.0 as u32, SIZE.1 as u32).unwrap();
    let png = tiny_skia::Pixmap::from_vec(rgba, size)
        .unwrap()
        .encode_png()
        .unwrap();
    if let Ok(dir) = bicraft_env::var("BICRAFT_GUIDE_PICTURES") {
        std::fs::write(Path::new(&dir).join(format!("{name}.png")), png).unwrap();
    }
}

#[test]
fn the_pictures_of_the_report_pages() {
    let mut h = open("Shop.pbip", shop);
    h.get_by_label("Harbour");
    picture(&mut h, "first-report");

    let mut h = open("Stores.pbip", || stores(false));
    h.get_by_label("Model view").click();
    steps(&mut h, 4);
    h.state_mut().ribbon_tab = RTab::Model;
    steps(&mut h, 4);
    h.get_by_label("Manage relationships");
    picture(&mut h, "workbook");

    let mut h = open("Retail executive", || {
        let mut s = Session::new();
        run(
            &mut s,
            "template.new",
            json!({"id": "retail", "lang": "en", "as_of": "2026-12-10"}),
        );
        s
    });
    h.get_by_label("Stores");
    picture(&mut h, "template");
}

#[test]
fn the_pictures_of_the_pages_on_measures() {
    let mut h = open("Stores.pbip", || stores(true));
    h.get_by_label("Orders").click();
    steps(&mut h, 3);
    h.get_by_label("Sales YTD");
    crate::formula::pick(
        &h.ctx,
        crate::formula::Kind::Measure,
        Some("Orders"),
        "Sales YTD",
        false,
    );
    wait(&mut h, "its formula in the bar", |h| {
        h.state().formula.text.contains("TOTALYTD")
    });
    picture(&mut h, "dates");

    h.state_mut().tab = Tab::Query;
    steps(&mut h, 4);
    h.get_by_label("Orders").click();
    steps(&mut h, 3);
    let at = h.get_by_label("Margin %").rect().center();
    right_click(&mut h, at);
    steps(&mut h, 3);
    h.get_by_label("Define with references").click();
    wait(&mut h, "the query's answer", |h| {
        let q = h.state().cmd.dax_query.active_tab();
        q.is_some_and(|q| !q.running && q.outcome.is_some())
    });
    h.get_by_label("1 row");
    picture(&mut h, "measures");
}

#[test]
fn the_pictures_of_the_pages_on_looks() {
    let mut h = open("Stores.pbip", || stores(true));
    h.state_mut().ribbon_tab = RTab::Design;
    steps(&mut h, 3);
    crate::theme_dialog::open(h.state_mut());
    let d = h.state_mut().cmd.theme.as_mut().unwrap();
    d.name = "Company".into();
    for (c, new) in d.colors.iter_mut().zip(["#0B3C5D", "#D9B310"]) {
        *c = new.into();
    }
    steps(&mut h, 4);
    h.get_by_label("Theme colors");
    picture(&mut h, "theme");

    let mut h = open("Stores.pbip", || stores(true));
    command(
        &mut h,
        "theme.set",
        json!({"theme": {"name": "Company", "dataColors": ["#0B3C5D", "#D9B310"]}}),
    );
    command(&mut h, "visual.mobile_auto", json!({"page": "Page 1"}));
    h.state_mut().ribbon_tab = RTab::View;
    steps(&mut h, 3);
    h.get_by_label("Mobile layout").click();
    steps(&mut h, 6);
    picture(&mut h, "phone");

    let mut h = open("Shop.pbip", || {
        let mut s = shop();
        run(&mut s, "page.add", json!({"display_name": "Page 2"}));
        let p = s.report.as_ref().unwrap().pages[1].name.clone();
        run(&mut s, "page.set_active", json!({"page": p}));
        let flow = json!([{"role": "source", "field": "orders[Category]"}, {"role": "destination", "field": "orders[Store]"},
                          {"role": "weight", "field": "Sum(orders[Amount])"}]);
        add(&mut s, &p, "bicraftSankey", [20, 20, 1240, 680], flow);
        saved(s)
    });
    h.get_by_label("Page 2").click();
    steps(&mut h, 6);
    picture(&mut h, "visuals");
}

#[test]
fn the_pictures_of_the_pages_for_several_people() {
    let tmp = TempDir::new("guide-pictures");
    let (before, after) = (tmp.path().join("Shop-before.pbix"), tmp.path().join("Shop.pbix"));
    let mut s = shop();
    run(&mut s, "file.save_as", json!({"path": before}));
    run(
        &mut s,
        "measure.set",
        json!({"name": "Sales", "expression": "SUMX(orders, orders[Amount])"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "orders", "name": "Units sold", "expression": "SUM(orders[Units])"}),
    );
    run(&mut s, "page.add", json!({"display_name": "Stores"}));
    run(&mut s, "file.save_as", json!({"path": after}));
    let old = before.clone();
    let mut h = open(&before.to_string_lossy(), move || {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": old}));
        s
    });
    h.state_mut().shell.pick_file = Some(Box::new(move |_, slot| {
        *slot.borrow_mut() = Some(Some(after.clone()))
    }));
    h.get_by_label("File").click();
    steps(&mut h, 3);
    h.get_by_label("Export").click();
    steps(&mut h, 3);
    h.get_by_label("Compare with another file").click();
    steps(&mut h, 3);
    h.get_by_label("Choose a file…").click();
    wait(&mut h, "the differences", |h| {
        matches!(&h.state().output, Some(("compare", Some(Ok(_)))))
    });
    // (the folder of this run says nothing to a reader)
    if let Some((_, Some(Ok(v)))) = &mut h.state_mut().output {
        let folder = serde_json::to_string(&tmp.path().to_string_lossy()).unwrap();
        *v = serde_json::from_str(&v.to_string().replace(folder.trim_matches('"'), "/srv/reports")).unwrap();
    }
    steps(&mut h, 3);
    h.get_by_label_contains("Units sold");
    picture(&mut h, "compare");

    let mut h = open("Agent.pbip", || {
        let mut s = load("Agent", "orders.csv", &["orders"]);
        run(
            &mut s,
            "model.add_date_table",
            json!({"auto": true, "relate_to": ["orders[Date]"]}),
        );
        for (name, expression) in [
            ("Sales", "SUM(orders[Amount])"),
            ("Sales LY", "CALCULATE([Sales], SAMEPERIODLASTYEAR('Date'[Date]))"),
        ] {
            run(
                &mut s,
                "measure.add",
                json!({"table": "orders", "name": name, "expression": expression, "format_string": "#,0"}),
            );
        }
        run(&mut s, "report.new", json!({}));
        let p = page(&s);
        let line = json!([{"role": "Category", "field": "Date[Month Year]"}, {"role": "Y", "field": "[Sales]"},
                          {"role": "Y", "field": "[Sales LY]"}]);
        add(&mut s, &p, "lineChart", [20, 20, 1240, 330], line);
        let cross = json!([{"role": "Rows", "field": "orders[Category]"}, {"role": "Columns", "field": "orders[Store]"},
                           {"role": "Values", "field": "[Sales]"}]);
        add(&mut s, &p, "pivotTable", [20, 370, 1240, 330], cross);
        saved(s)
    });
    picture(&mut h, "agent");

    let mut h = open("Shop.pbix", shop);
    h.state_mut().access = Some("reader".into());
    crate::reading::on_access(h.state_mut());
    steps(&mut h, 6);
    h.get_by_label("Export to PDF");
    picture(&mut h, "share");
}
