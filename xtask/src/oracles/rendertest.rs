//! `oracle-gen rendertest`: the render test report (G146, docs/dev/render.md "Render test report"):
//! one stable synthetic PBIP with a page per visual family BIcraft draws and pages for the
//! cross-cutting features (titles, data labels, axes, legends, conditional formatting, small
//! multiples, page sizes), each visual keyed and described by what it shows.
//! Role: create report (oracle)
//!
//! ```text
//! cargo xtask oracle-gen rendertest DIR         -> DIR/cmds.json, DIR/layout.json
//! bicraft-cli run --file DIR/cmds.json          -> DIR/RenderTest.pbip (+ its folders)
//! cargo xtask oracle-gen rendertest DIR canon   -> the project's GUIDs numbered in order
//! ```
//! The committed copy is `testsupport/rendertest/` (`rendertest_tests.rs` regenerates it and
//! checks every page's drawing). Same bytes on every platform: the visuals and pages are named
//! from their keys and `canon` replaces the random lineage tags and logical ids.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Cmds, fields, join, merged, py_float, stable_name, wave_amount, write_json};

/// The project's name (`DIR/RenderTest.pbip`).
pub const PROJECT: &str = "RenderTest";

const R: &str = "Sales[Region]";
const CA: &str = "Sales[Category]";
const D: &str = "Sales[Date]";
const CO: &str = "Sales[Country]";
const QTY: &str = "Sales[Qty]";

/// The single-select slicer. With nothing selected Desktop 2.161.732.0 selects its first item and
/// the page shows only that item's rows (docs/dev/render.md, "Titles, line width, action buttons and
/// single select"), so its interactions with the other visuals of its page are off: they show
/// all their items.
const SINGLE_SELECT: &str = "Slicer single select, Category";

pub const REGIONS: [&str; 5] = ["North", "South", "East", "West", "Central"];
/// The country each region is placed in on the maps (Natural Earth names, drawn offline).
const COUNTRIES: [&str; 5] = ["Norway", "Spain", "Poland", "Portugal", "Germany"];
pub const CATEGORIES: [&str; 3] = ["Bikes", "Clothing", "Accessories"];
/// Two products per category (the `Products` hierarchy's second level).
const PRODUCTS: [[&str; 2]; 3] = [
    ["Road Bike", "City Bike"],
    ["Jersey", "Gloves"],
    ["Helmet", "Lights"],
];

/// One visual: its page, key (what it shows), type, rectangle, fields, the texts it must draw
/// and the commands that format it (`page` and `visual` are added).
pub struct Item {
    pub page: &'static str,
    pub key: &'static str,
    pub ty: &'static str,
    pub rect: (i64, i64, i64, i64),
    pub fields: Vec<(&'static str, &'static str)>,
    pub expect: Vec<&'static str>,
    pub extra: Vec<(&'static str, Value)>,
}

impl Item {
    /// The PBIR name `visual.add` gives this key.
    pub fn name(&self) -> String {
        stable_name(&format!("{}/{}", stable_name(self.page), self.key))
    }
}

/// One page: its key and display name, size and `page.format` size preset.
pub struct Page {
    pub key: &'static str,
    pub width: i64,
    pub height: i64,
    pub size: Option<&'static str>,
}

/// `Sales`: 5 regions × 3 categories × 2 products × 12 months of 2025.
fn csv() -> String {
    let mut s = String::from("Date,Region,Country,Category,Product,Amount,Cost,Qty\n");
    let mut k: i64 = 0;
    for (ri, (r, co)) in (0i64..).zip(REGIONS.iter().zip(COUNTRIES)) {
        for (ci, (c, ps)) in (0i64..).zip(CATEGORIES.iter().zip(PRODUCTS)) {
            for (pi, p) in (0i64..).zip(ps) {
                for m in 1..=12i64 {
                    k += 1;
                    let amt = wave_amount(ri, ci, m) * if pi == 0 { 0.6 } else { 0.4 };
                    let amt = (amt * 100.0).round() / 100.0;
                    let cost = (amt * 62.0).round() / 100.0;
                    let _ = writeln!(
                        s,
                        "2025-{m:02}-01,{r},{co},{c},{p},{},{},{}",
                        py_float(amt),
                        py_float(cost),
                        (k * 7) % 23 + 3
                    );
                }
            }
        }
    }
    s
}

/// `visual.format` objects: `[(object, property, value)]`.
fn objs(list: &[(&str, &str, Value)]) -> (&'static str, Value) {
    let o: Vec<Value> = list
        .iter()
        .map(|(o, p, v)| json!({"object": o, "property": p, "value": v}))
        .collect();
    ("visual.format", json!({"objects": o}))
}

/// Data labels shown, at `pos` when given.
fn labels(pos: Option<&str>) -> (&'static str, Value) {
    let mut l = vec![("labels", "show", json!(true))];
    if let Some(p) = pos {
        l.push(("labels", "labelPosition", json!(p)));
    }
    objs(&l)
}

fn legend(position: &str) -> (&'static str, Value) {
    (
        "visual.format",
        json!({"legend": {"show": true, "position": position}}),
    )
}

fn axis(params: Value) -> (&'static str, Value) {
    ("visual.axis", params)
}

/// Every page in order, then every visual.
pub fn report() -> (Vec<Page>, Vec<Item>) {
    let pages = [
        ("Columns and bars", None, 1280, 720),
        ("Lines and areas", None, 1280, 720),
        ("Ribbon waterfall funnel scatter", None, 1280, 720),
        ("Pie donut treemap", None, 1280, 720),
        ("Cards KPI gauge", None, 1280, 720),
        ("Tables and matrices", None, 1280, 720),
        ("Slicers", None, 1280, 720),
        ("Text shapes buttons", None, 1280, 720),
        ("Maps", None, 1280, 720),
        ("Decomposition and influencers", None, 1280, 720),
        ("Titles", None, 1280, 720),
        ("Data labels", None, 1280, 720),
        ("Axes and gridlines", None, 1280, 720),
        ("Legends", None, 1280, 720),
        ("Conditional formatting", None, 1280, 720),
        ("Small multiples", None, 1280, 720),
        ("Page 4 by 3", Some("4:3"), 960, 720),
        ("Page letter", Some("letter"), 816, 1056),
        ("Page custom tall", None, 600, 900),
    ]
    .into_iter()
    .map(|(key, size, width, height)| Page {
        key,
        width,
        height,
        size,
    })
    .collect();
    (pages, items())
}

/// The visuals of every page; on a 1280 × 720 page, a grid of three columns and two rows.
#[rustfmt::skip]
fn items() -> Vec<Item> {
    let mut out = Vec::new();
    let mut page;
    let mut v = |p: &'static str,
                 key: &'static str,
                 ty: &'static str,
                 rect: (i64, i64, i64, i64),
                 f: &[(&'static str, &'static str)],
                 expect: &[&'static str],
                 extra: Vec<(&'static str, Value)>| {
        out.push(Item {
            page: p,
            key,
            ty,
            rect,
            fields: f.to_vec(),
            expect: expect.to_vec(),
            extra,
        });
    };
    // the six cells of a 1280 × 720 page
    let g = |i: i64| (20 + i % 3 * 420, 20 + i / 3 * 350, 400, 330);
    let rt = [("Category", R), ("Y", "[Total]")];
    let rct = [("Category", R), ("Series", CA), ("Y", "[Total]")];
    let dt = [("Category", D), ("Y", "[Total]")];
    let dct = [("Category", D), ("Series", CA), ("Y", "[Total]")];
    let regions: &[&str] = &["East", "West"];

    page = "Columns and bars";
    v(page, "Clustered column, Total by Region", "clusteredColumnChart", g(0), &rt, regions, vec![]);
    v(page, "Stacked column, Total by Region and Category", "columnChart", g(1), &rct, &["East", "Bikes"], vec![]);
    v(page, "100% stacked column, Total by Region and Category", "hundredPercentStackedColumnChart", g(2), &rct, &["East", "Bikes"], vec![]);
    v(page, "Clustered bar, Total and Cost Total by Region", "clusteredBarChart", g(3), &[("Category", R), ("Y", "[Total]"), ("Y", "[Cost Total]")], regions, vec![]);
    v(page, "Stacked bar, Total by Region and Category", "barChart", g(4), &rct, &["East", "Bikes"], vec![]);
    v(page, "100% stacked bar, Total by Region and Category", "hundredPercentStackedBarChart", g(5), &rct, &["East", "Bikes"], vec![]);

    page = "Lines and areas";
    v(page, "Line, Total and Cost Total by Date", "lineChart", g(0), &[("Category", D), ("Y", "[Total]"), ("Y", "[Cost Total]")], &["Total"], vec![]);
    v(page, "Area, Total by Date", "areaChart", g(1), &dt, &["Total"], vec![]);
    v(page, "Stacked area, Total by Date and Category", "stackedAreaChart", g(2), &dct, &["Bikes"], vec![]);
    v(page, "100% stacked area, Total by Date and Category", "hundredPercentStackedAreaChart", g(3), &dct, &["Bikes"], vec![]);
    v(page, "Line and clustered column, Total and Margin % by Region", "lineClusteredColumnComboChart", g(4), &[("Category", R), ("Y", "[Total]"), ("Y2", "[Margin %]")], regions, vec![]);
    v(page, "Line and stacked column, Total by Category and Units", "lineStackedColumnComboChart", g(5), &[("Category", R), ("Series", CA), ("Y", "[Total]"), ("Y2", "[Units]")], regions, vec![]);

    page = "Ribbon waterfall funnel scatter";
    v(page, "Ribbon, Total by Region and Category", "ribbonChart", g(0), &rct, &["East", "Bikes"], vec![]);
    v(page, "Waterfall, Total by Region", "waterfallChart", g(1), &rt, &["East", "Total"], vec![]);
    v(page, "Waterfall with breakdown, Total by Region and Category", "waterfallChart", g(2), &[("Category", R), ("Breakdown", CA), ("Y", "[Total]")], &["East"], vec![]);
    v(page, "Funnel, Total by Region", "funnel", g(3), &rt, regions, vec![]);
    v(page, "Scatter, Units and Total by Region", "scatterChart", g(4), &[("Category", R), ("X", "[Units]"), ("Y", "[Total]")], &["Units"], vec![]);
    v(page, "Scatter with size, Units, Total and Margin % by Region", "scatterChart", g(5), &[("Category", R), ("X", "[Units]"), ("Y", "[Total]"), ("Size", "[Margin %]")], &["Units"], vec![]);

    page = "Pie donut treemap";
    v(page, "Pie, Total by Region", "pieChart", g(0), &rt, &["East"], vec![]);
    v(page, "Donut, Total by Category", "donutChart", g(1), &[("Category", CA), ("Y", "[Total]")], &["Bikes"], vec![]);
    v(page, "Treemap, Total by Region", "treemap", g(2), &[("Group", R), ("Values", "[Total]")], &["North"], vec![]);
    v(page, "Treemap with details, Total by Category and Product", "treemap", g(3), &[("Group", CA), ("Details", "Sales[Product]"), ("Values", "[Total]")], &["Bikes"], vec![]);
    v(page, "Pie with labels, Total by Category", "pieChart", g(4), &[("Category", CA), ("Y", "[Total]")], &["Bikes"], vec![labels(None)]);
    v(page, "Donut with legend at the right, Total by Region", "donutChart", g(5), &rt, &["East"], vec![legend("Right")]);

    page = "Cards KPI gauge";
    v(page, "Card, Total", "card", (20, 20, 300, 160), &[("Values", "[Total]")], &["Total"], vec![]);
    v(page, "New card, Total, Units and Margin %", "cardVisual", (340, 20, 600, 160), &[("Data", "[Total]"), ("Data", "[Units]"), ("Data", "[Margin %]")], &["Units"], vec![]);
    v(page, "Multi-row card, Region, Total and Units", "multiRowCard", (960, 20, 300, 330), &[("Values", R), ("Values", "[Total]"), ("Values", "[Units]")], &["North"], vec![]);
    v(page, "KPI, Total against Goal by Date", "kpi", (20, 200, 440, 250), &[("Indicator", "[Total]"), ("TrendLine", D), ("Goal", "[Goal]")], &["Goal"], vec![]);
    v(page, "Gauge, Margin %", "gauge", (480, 200, 460, 250), &[("Y", "[Margin %]")], &["Margin"], vec![]);
    v(page, "Gauge with target, Total and Goal", "gauge", (20, 470, 440, 230), &[("Y", "[Total]"), ("TargetValue", "[Goal]")], &["Total"], vec![]);

    page = "Tables and matrices";
    v(page, "Table, Region, Total, Units and Margin %", "tableEx", (20, 20, 600, 330), &[("Values", R), ("Values", "[Total]"), ("Values", "[Units]"), ("Values", "[Margin %]")], &["Region", "North", "Total"], vec![]);
    v(page, "Matrix, Total by Region and Category", "pivotTable", (640, 20, 620, 330), &[("Rows", R), ("Columns", CA), ("Values", "[Total]")], &["North", "Bikes"], vec![]);
    v(page, "Matrix on the Products hierarchy, expanded, Total and Units", "pivotTable", (20, 370, 600, 330), &[("Values", "[Total]"), ("Values", "[Units]")], &["Bikes"], vec![("visual.bind_hierarchy", json!({"role": "Rows", "hierarchy": "Products", "table": "Sales"}))]);
    v(page, "Table with totals off, Category and Total", "tableEx", (640, 370, 620, 330), &[("Values", CA), ("Values", "[Total]")], &["Bikes"], vec![objs(&[("total", "totals", json!(false))])]);

    page = "Slicers";
    let mode = |m: &str| objs(&[("data", "mode", json!(m))]);
    v(page, "Slicer list, Region", "slicer", (20, 20, 240, 250), &[("Values", R)], &["North"], vec![]);
    v(page, "Slicer list with Select all, Category", "slicer", (280, 20, 240, 200), &[("Values", CA)], &["Bikes"], vec![objs(&[("selection", "selectAllCheckboxEnabled", json!(true))])]);
    v(page, SINGLE_SELECT, "slicer", (540, 20, 240, 200), &[("Values", CA)], &["Bikes"], vec![objs(&[("selection", "strictSingleSelect", json!(true))])]);
    v(page, "Slicer dropdown, Region", "slicer", (800, 20, 240, 70), &[("Values", R)], &["Region"], vec![mode("Dropdown")]);
    v(page, "Slicer between, Qty", "slicer", (800, 110, 300, 120), &[("Values", QTY)], &["Qty"], vec![mode("Between")]);
    v(page, "Slicer tiles horizontal, Category", "slicer", (20, 300, 600, 80), &[("Values", CA)], &["Bikes"], vec![objs(&[("general", "orientation", json!(1))])]);
    v(page, "Slicer between dates, Date", "slicer", (640, 300, 400, 120), &[("Values", D)], &["Date"], vec![mode("Between")]);
    v(page, "Button slicer, Category", "advancedSlicerVisual", (20, 420, 600, 160), &[("Values", CA)], &["Bikes"], vec![]);
    v(page, "List slicer, Region", "listSlicer", (640, 440, 280, 260), &[("Values", R)], &["North"], vec![]);
    v(page, "Text slicer, Product", "textSlicer", (940, 440, 320, 120), &[("Values", "Sales[Product]")], &[], vec![]);

    page = "Text shapes buttons";
    let shape = |s: &str| objs(&[("shape", "tileShape", json!(s))]);
    let icon = |s: &str| objs(&[("icon", "shapeType", json!(s))]);
    v(page, "Text box, two paragraphs", "textbox", (20, 20, 400, 140), &[], &["Render test report"], vec![("textbox.set", json!({"text": "Render test report\nOne page per visual family"}))]);
    v(page, "Shape, rectangle", "shape", (440, 20, 200, 120), &[], &[], vec![shape("rectangle")]);
    v(page, "Shape, oval", "shape", (660, 20, 200, 120), &[], &[], vec![shape("oval")]);
    v(page, "Shape, arrow", "shape", (880, 20, 200, 120), &[], &[], vec![shape("arrow")]);
    v(page, "Button, right arrow", "actionButton", (20, 200, 120, 50), &[], &[], vec![icon("rightArrow")]);
    v(page, "Button, back", "actionButton", (160, 200, 120, 50), &[], &[], vec![icon("back")]);
    v(page, "Button, blank with text", "actionButton", (300, 200, 200, 50), &[], &["Next page"], vec![icon("blank"), objs(&[("text", "show", json!(true)), ("text", "text", json!("Next page"))])]);
    v(page, "Page navigator", "pageNavigator", (20, 300, 1240, 60), &[], &[], vec![]);

    page = "Maps";
    v(page, "Map, Total by Country", "map", (20, 20, 610, 400), &[("Category", CO), ("Size", "[Total]")], &[], vec![]);
    v(page, "Filled map, Country by Region", "filledMap", (650, 20, 610, 400), &[("Category", CO), ("Series", R)], &[], vec![]);

    page = "Decomposition and influencers";
    v(page, "Decomposition tree, Total by Region and Category", "decompositionTreeVisual", (20, 20, 800, 400), &[("Analyze", "[Total]"), ("ExplainBy", R), ("ExplainBy", CA)], &["Total"], vec![]);
    v(page, "Key influencers, Qty by Region and Category", "keyDriversVisual", (20, 440, 1240, 260), &[("Target", QTY), ("ExplainBy", R), ("ExplainBy", CA)], &[], vec![]);

    page = "Titles";
    let title = |p: Value| ("visual.set_title", p);
    v(page, "Title automatic", "clusteredColumnChart", g(0), &rt, regions, vec![]);
    v(page, "Title off", "clusteredColumnChart", g(1), &rt, regions, vec![title(json!({"show": false}))]);
    v(page, "Title custom centred bold", "clusteredColumnChart", g(2), &rt, &["Custom centred title"], vec![title(json!({"title": "Custom centred title", "alignment": "center", "bold": true}))]);
    v(page, "Title with subtitle", "clusteredColumnChart", g(3), &rt, &["A subtitle"], vec![("visual.format", json!({"subtitle": "A subtitle"}))]);
    v(page, "Title with subtitle and divider", "clusteredColumnChart", g(4), &rt, &["A subtitle"], vec![("visual.format", json!({"subtitle": "A subtitle"})), objs(&[("divider", "show", json!(true))])]);
    v(page, "Title off with subtitle and divider on", "clusteredColumnChart", g(5), &rt, regions, vec![title(json!({"show": false})), ("visual.format", json!({"subtitle": "Not drawn"})), objs(&[("divider", "show", json!(true))])]);

    page = "Data labels";
    v(page, "Labels inside end, Total and Cost Total by Region", "clusteredColumnChart", g(0), &[("Category", R), ("Y", "[Total]"), ("Y", "[Cost Total]")], regions, vec![labels(Some("InsideEnd"))]);
    v(page, "Labels outside end, Total by Region", "clusteredColumnChart", g(1), &rt, regions, vec![labels(Some("OutsideEnd"))]);
    v(page, "Labels inside centre, Total by Region", "clusteredColumnChart", g(2), &rt, regions, vec![labels(Some("InsideCenter"))]);
    v(page, "Labels inside base, Total by Region", "clusteredColumnChart", g(3), &rt, regions, vec![labels(Some("InsideBase"))]);
    v(page, "Labels on stacked bar, Total by Region and Category", "barChart", g(4), &rct, regions, vec![labels(None)]);
    v(page, "Labels on line, Total by Date", "lineChart", g(5), &dt, &["Total"], vec![labels(None)]);

    page = "Axes and gridlines";
    v(page, "Axes default", "clusteredColumnChart", g(0), &rt, regions, vec![]);
    v(page, "X axis off", "clusteredColumnChart", g(1), &rt, &[], vec![axis(json!({"axis": "x", "show": false}))]);
    v(page, "Y axis off", "clusteredColumnChart", g(2), &rt, regions, vec![axis(json!({"axis": "y", "show": false}))]);
    v(page, "Axis titles off, gridlines off", "clusteredColumnChart", g(3), &rt, regions, vec![axis(json!({"axis": "x", "title": false})), axis(json!({"axis": "y", "title": false, "gridlines": false}))]);
    v(page, "Gridlines dashed, display units thousands", "clusteredColumnChart", g(4), &rt, regions, vec![axis(json!({"axis": "y", "gridlines": {"show": true, "style": "dashed"}, "display_units": "thousands"}))]);
    v(page, "Y axis from 1000 to 30000, log scale", "clusteredColumnChart", g(5), &rt, regions, vec![axis(json!({"axis": "y", "scale": "log", "min": 1000, "max": 30000}))]);

    page = "Legends";
    v(page, "Legend top", "columnChart", g(0), &rct, &["Bikes"], vec![legend("Top")]);
    v(page, "Legend bottom", "columnChart", g(1), &rct, &["Bikes"], vec![legend("Bottom")]);
    v(page, "Legend left", "columnChart", g(2), &rct, &["Bikes"], vec![legend("Left")]);
    v(page, "Legend right", "columnChart", g(3), &rct, &["Bikes"], vec![legend("Right")]);
    v(page, "Legend top centre", "lineChart", g(4), &dct, &["Bikes"], vec![legend("TopCenter")]);
    v(page, "Legend off", "columnChart", g(5), &rct, regions, vec![("visual.format", json!({"legend": false}))]);

    page = "Conditional formatting";
    let cf = |p: Value| ("visual.conditional", p);
    v(page, "Table, background gradient on Total", "tableEx", (20, 20, 400, 330), &[("Values", R), ("Values", "[Total]")], &["North"], vec![cf(json!({"target": "background", "series": "[Total]", "rule": {"gradient": {"field": "[Total]", "min": "#FFFFFF", "max": "#118DFF"}}}))]);
    v(page, "Table, font colour rules on Units", "tableEx", (440, 20, 400, 330), &[("Values", R), ("Values", "[Units]")], &["North"], vec![cf(json!({"target": "font_color", "series": "[Units]", "rule": {"rules": {"field": "[Units]", "cases": [{"op": ">=", "value": 1100, "color": "#107C10"}, {"op": "<", "value": 1100, "color": "#A4262C"}]}}}))]);
    v(page, "Table, data bars on Total", "tableEx", (860, 20, 400, 330), &[("Values", R), ("Values", "[Total]")], &["North"], vec![cf(json!({"target": "data_bars", "series": "[Total]", "rule": {"data_bars": {}}}))]);
    v(page, "Table, icons on Margin %", "tableEx", (20, 370, 400, 330), &[("Values", R), ("Values", "[Margin %]")], &["North"], vec![cf(json!({"target": "icon", "series": "[Margin %]", "rule": {"icons": {"field": "[Margin %]", "cases": [{"op": ">=", "value": 0.38, "icon": "circleGreen"}, {"op": "<", "value": 0.38, "icon": "circleRed"}]}}}))]);
    v(page, "Column, data colour gradient on Total", "clusteredColumnChart", (440, 370, 400, 330), &rt, regions, vec![cf(json!({"target": "data_color", "rule": {"gradient": {"field": "[Total]", "min": "#DEEFFF", "max": "#0B5394"}}}))]);
    v(page, "Matrix, background rules on Total", "pivotTable", (860, 370, 400, 330), &[("Rows", R), ("Columns", CA), ("Values", "[Total]")], &["North"], vec![cf(json!({"target": "background", "series": "[Total]", "rule": {"rules": {"field": "[Total]", "cases": [{"op": ">=", "value": 30000, "color": "#C7E0F4"}]}}}))]);

    page = "Small multiples";
    let sm = |rows: i64, cols: i64| ("visual.small_multiples", json!({"field": CA, "rows": rows, "columns": cols}));
    v(page, "Small multiples column, Total by Region per Category", "clusteredColumnChart", (20, 20, 610, 330), &rt, &["Bikes"], vec![sm(1, 3)]);
    v(page, "Small multiples line, Total by Date per Category", "lineChart", (650, 20, 610, 330), &dt, &["Bikes"], vec![sm(1, 3)]);
    v(page, "Small multiples bar, Total by Region per Category, 2 by 2", "clusteredBarChart", (20, 370, 1240, 330), &rt, &["Bikes"], vec![sm(2, 2)]);

    page = "Page 4 by 3";
    v(page, "4:3 page, column Total by Region", "clusteredColumnChart", (20, 20, 450, 330), &rt, regions, vec![]);
    v(page, "4:3 page, table Region and Total", "tableEx", (490, 20, 450, 330), &[("Values", R), ("Values", "[Total]")], &["North"], vec![]);
    v(page, "4:3 page, line Total by Date", "lineChart", (20, 370, 920, 330), &dt, &["Total"], vec![]);

    page = "Page letter";
    v(page, "Letter page, bar Total by Region", "clusteredBarChart", (20, 20, 776, 400), &rt, regions, vec![]);
    v(page, "Letter page, matrix Total by Region and Category", "pivotTable", (20, 440, 776, 400), &[("Rows", R), ("Columns", CA), ("Values", "[Total]")], &["North"], vec![]);
    v(page, "Letter page, card Total", "card", (20, 860, 776, 176), &[("Values", "[Total]")], &["Total"], vec![]);

    page = "Page custom tall";
    v(page, "Tall page, column Total by Category", "clusteredColumnChart", (20, 20, 560, 420), &[("Category", CA), ("Y", "[Total]")], &["Bikes"], vec![]);
    v(page, "Tall page, donut Total by Region", "donutChart", (20, 460, 560, 420), &rt, &["East"], vec![]);
    out
}

/// The command list `bicraft-cli run --file` runs to write `DIR/RenderTest.pbip`.
pub fn cmds(dir: &str) -> Value {
    let (pages, items) = report();
    let mut c = Cmds::default();
    c.c("model.new", json!({"name": PROJECT}));
    c.c(
        "table.import",
        json!({"name": "Sales", "csv": csv(), "types": {
            "Date": "dateTime", "Amount": "double", "Cost": "double", "Qty": "int64"}}),
    );
    for (n, e, f) in [
        ("Total", "SUM(Sales[Amount])", "#,0"),
        ("Cost Total", "SUM(Sales[Cost])", "#,0"),
        ("Margin %", "DIVIDE([Total]-[Cost Total],[Total])", "0.0%"),
        ("Units", "SUM(Sales[Qty])", "#,0"),
        ("Goal", "[Total]*0.95", "#,0"),
    ] {
        c.c(
            "measure.add",
            json!({"table": "Sales", "name": n, "expression": e, "format_string": f}),
        );
    }
    c.c(
        "hierarchy.add",
        json!({"table": "Sales", "name": "Products", "levels": ["Category", "Product"]}),
    );
    // report.new names Desktop's new-report base theme (Fluent 2); its blank page goes
    c.c("report.new", json!({}));
    for p in &pages {
        c.c(
            "page.add",
            json!({"display_name": p.key, "width": p.width, "height": p.height, "key": p.key}),
        );
        if let Some(size) = p.size {
            c.c("page.format", json!({"page": p.key, "size": size}));
        }
    }
    c.c("page.remove", json!({"page": "Page 1"}));
    for it in &items {
        let (x, y, w, h) = it.rect;
        let mut p = json!({"page": it.page, "visual_type": it.ty, "x": x, "y": y,
                           "width": w, "height": h, "key": it.key});
        if !it.fields.is_empty() {
            p["fields"] = fields(&it.fields);
        }
        c.c("visual.add", p);
        let at = json!({"page": it.page, "visual": it.name()});
        c.c("visual.format", merged(at.clone(), json!({"alt_text": it.key})));
        for (cmd, params) in &it.extra {
            c.c(cmd, merged(at.clone(), params.clone()));
        }
    }
    if let Some(s) = items.iter().find(|it| it.key == SINGLE_SELECT) {
        let rules: Vec<Value> = items
            .iter()
            .filter(|it| it.page == s.page && it.key != s.key)
            .map(|it| json!({"source": s.name(), "target": it.name(), "type": "none"}))
            .collect();
        c.c("page.interactions", json!({"page": s.page, "rules": rules}));
    }
    c.c("project.new", json!({"dir": dir, "name": PROJECT}));
    c.value()
}

/// Every visual's page and rectangle, named by its key (what `render-compare` reads), with its
/// PBIR name, type and the texts it must draw.
pub fn layout() -> Value {
    let (pages, items) = report();
    Value::Array(
        items
            .iter()
            .map(|it| {
                let page = pages.iter().position(|p| p.key == it.page).unwrap_or(0);
                let (x, y, w, h) = it.rect;
                json!({"page": page, "page_name": it.page, "type": it.key, "name": it.name(),
                       "visual_type": it.ty, "x": x, "y": y, "width": w, "height": h,
                       "expect": it.expect})
            })
            .collect(),
    )
}

/// `oracle-gen rendertest DIR [canon]`.
pub fn run(dir: &str, canon: bool) -> Result<(), String> {
    let d = Path::new(dir);
    if canon {
        let n = canonicalize(d)?;
        println!("{n} GUIDs numbered in {}", d.display());
        return Ok(());
    }
    std::fs::create_dir_all(d).map_err(|e| format!("{dir}: {e}"))?;
    write_json(&d.join("cmds.json"), &cmds(dir), 1)?;
    write_json(&d.join("layout.json"), &layout(), 1)?;
    println!(
        "next: bicraft-cli run --file {}, then cargo xtask oracle-gen rendertest {dir} canon",
        join(dir, &["cmds.json"])
    );
    Ok(())
}

/// The project's files (`.pbip`, `.SemanticModel/`, `.Report/`) under `dir`, sorted by their
/// path relative to it, `/`-separated; Desktop's local `.pbi` files are left out.
pub fn project_files(dir: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<(), String> {
        let rd = std::fs::read_dir(d).map_err(|e| format!("{}: {e}", d.display()))?;
        for e in rd {
            let p = e.map_err(|e| format!("{}: {e}", d.display()))?.path();
            let rel = p
                .strip_prefix(base)
                .map_err(|e| e.to_string())?
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n == ".pbi") {
                    continue;
                }
                walk(base, &p, out)?;
            } else {
                out.push((rel, p));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let p = e.map_err(|e| e.to_string())?.path();
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ours = name == format!("{PROJECT}.pbip")
            || name == format!("{PROJECT}.SemanticModel")
            || name == format!("{PROJECT}.Report");
        if !ours {
            continue;
        }
        if p.is_dir() {
            walk(dir, &p, &mut out)?;
        } else {
            out.push((name, p));
        }
    }
    out.sort();
    Ok(out)
}

/// Whether `s` is a GUID like `01234567-89ab-cdef-0123-456789abcdef`.
fn is_guid(s: &[u8]) -> bool {
    s.len() == 36
        && s.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// Replaces every GUID in the project's text files by `00000000-0000-4000-8000-<n>`, numbered
/// in order of first appearance (files in path order), so the same report gives the same bytes.
/// Returns the number of distinct GUIDs.
pub fn canonicalize(dir: &Path) -> Result<usize, String> {
    let files = project_files(dir)?;
    if files.is_empty() {
        return Err(format!(
            "no {PROJECT} project in {}: run `bicraft-cli run --file` on its cmds.json first",
            dir.display()
        ));
    }
    let mut ids: BTreeMap<String, usize> = BTreeMap::new();
    for (_, path) in files {
        let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let b = text.as_bytes();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        let mut changed = false;
        while i < b.len() {
            let window = b.get(i..i.saturating_add(36));
            let starts = i == 0 || b.get(i - 1).is_some_and(|c| !c.is_ascii_hexdigit());
            let ends = b.get(i + 36).is_none_or(|c| !c.is_ascii_hexdigit());
            if let Some(w) = window.filter(|w| starts && ends && is_guid(w)) {
                let key = String::from_utf8_lossy(w).to_ascii_lowercase();
                let next = ids.len() + 1;
                let n = *ids.entry(key).or_insert(next);
                let _ = write!(out, "00000000-0000-4000-8000-{n:012x}");
                i += 36;
                changed = true;
                continue;
            }
            // copy one UTF-8 character
            let len = text
                .get(i..)
                .and_then(|t| t.chars().next())
                .map_or(1, char::len_utf8);
            out.push_str(text.get(i..i + len).unwrap_or_default());
            i += len;
        }
        if changed {
            std::fs::write(&path, out).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    Ok(ids.len())
}
