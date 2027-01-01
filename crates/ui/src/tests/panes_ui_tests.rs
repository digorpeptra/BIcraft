//! The Report view's Data and Build panes on an engine session (`panes.rs`): a field dragged to
//! a well, onto a visual on the canvas, reordered, removed by × and by dragging it out; the box
//! of a field; the type picker; undo; a reader's read-only panes; the same frames in both shells.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::{fixed, frame, harness, loaded, shell_app, shop_snapshot};
use crate::App;
use crate::ribbon::VisualSel;
use crate::shell::Caps;

/// Sales(Category, Amount) with [Total]; one page with a slicer (Category), a card ([Total]) and
/// a column chart (Category, [Total]).
fn shop_session() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Category", "Amount"}, {{"Wheels", 100}, {"Toys", 5}, {"Games", 20}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Category", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (ty, rect, fields) in [
        (
            "slicer",
            [20, 20, 220, 260],
            json!([{"role": "Values", "field": "Sales[Category]"}]),
        ),
        (
            "card",
            [260, 20, 240, 120],
            json!([{"role": "Values", "field": "[Total]"}]),
        ),
        (
            "clusteredColumnChart",
            [260, 160, 600, 400],
            json!([{"role": "Category", "field": "Sales[Category]"}, {"role": "Y", "field": "[Total]"}]),
        ),
    ] {
        s.execute(
            "visual.add",
            &json!({"page": page, "visual_type": ty, "x": rect[0], "y": rect[1], "width": rect[2],
                    "height": rect[3], "fields": fields}),
        )
        .unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The window on a fresh shop session, the report shown, a reader's when `reader`.
fn open(reader: bool) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, shop_session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 860.0));
    steps(&mut h, 6);
    if reader {
        h.state_mut().access = Some("reader".into());
    }
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() && h.state().placed.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

/// The visual of type `ty` on the first page.
pub(super) fn visual_named(h: &Harness<'_, App>, ty: &str) -> VisualSel {
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let page = &snap["report"]["pages"][0];
    let v = page["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == ty)
        .unwrap();
    VisualSel {
        page: page["name"].as_str().unwrap().into(),
        visual: v["name"].as_str().unwrap().into(),
    }
}

pub(super) fn select(h: &mut Harness<'_, App>, sel: &VisualSel) {
    h.state_mut().cmd.visual = Some(sel.clone());
    steps(h, 3);
}

/// (role, field text) of every field of visual `sel`, from the latest snapshot.
pub(super) fn fields(h: &Harness<'_, App>, sel: &VisualSel) -> Vec<(String, String)> {
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    snap["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
        .find(|v| v["name"] == sel.visual.as_str())
        .map(|v| {
            v["fields"]
                .as_array()
                .unwrap()
                .iter()
                .map(|f| {
                    (
                        f["role"].as_str().unwrap().to_string(),
                        f["text"].as_str().unwrap().to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(r, f)| (r.to_string(), f.to_string())).collect()
}

/// A pointer drag from `from` to `to`, as a person does it: press, move in steps, release (the
/// pointer stays).
pub(super) fn drag(h: &mut Harness<'_, App>, from: Pos2, to: Pos2) {
    h.hover_at(from);
    h.step();
    h.event(Event::PointerButton {
        pos: from,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for i in 1..=6 {
        let t = i as f32 / 6.0;
        h.hover_at(from + (to - from) * t);
        h.step();
    }
    h.event(Event::PointerButton {
        pos: to,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.step();
    steps(h, 4);
}

pub(super) fn center(h: &Harness<'_, App>, label: &str) -> Pos2 {
    h.get_by_label(label).rect().center()
}

/// The screen centre of visual `sel` on the page shown.
pub(super) fn on_canvas(h: &Harness<'_, App>, sel: &VisualSel) -> Pos2 {
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let v = snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == sel.visual.as_str())
        .unwrap()
        .clone();
    let placed = h.state().placed.unwrap();
    let n = |k: &str| v[k].as_f64().unwrap() as f32;
    placed.rect.min + Vec2::new(n("x") + n("width") / 2.0, n("y") + n("height") / 2.0) * placed.zoom
}

/// The accessible label of the node of `role` whose label contains every part of `parts`.
pub(super) fn label_with(h: &Harness<'_, App>, role: egui::accesskit::Role, parts: &[&str]) -> String {
    h.get_all_by_role(role)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| parts.iter().all(|p| l.contains(p)))
        .unwrap_or_else(|| panic!("no {role:?} labelled with {parts:?}"))
}

/// The well item of the field whose label contains `field`, in well `well`.
pub(super) fn item(h: &Harness<'_, App>, field: &str, well: &str) -> String {
    let suffix = format!(" in {well}");
    label_with(h, egui::accesskit::Role::Button, &[field, &suffix])
}

pub(super) fn expand_sales(h: &mut Harness<'_, App>) {
    if h.query_by_label("Amount").is_none() {
        h.get_by_label("Sales").click();
        steps(h, 3);
    }
    assert!(h.query_by_label("Amount").is_some(), "Sales lists its columns");
}

#[test]
fn drag_and_drop_edits_the_selected_visual() {
    let mut h = open(false);
    let chart = visual_named(&h, "clusteredColumnChart");
    let slicer = visual_named(&h, "slicer");
    select(&mut h, &chart);
    expand_sales(&mut h);
    // the wells of a column chart, by their captions
    for well in ["X-axis", "Y-axis", "Legend", "Small multiples", "Tooltips"] {
        h.get_by_label(well);
    }
    h.get_by_label("Total in Y-axis");

    // a number column onto Tooltips: bound there, summarized
    let (from, to) = (center(&h, "Amount"), center(&h, "Tooltips"));
    drag(&mut h, from, to);
    assert_eq!(
        fields(&h, &chart),
        pairs(&[
            ("Category", "Sales[Category]"),
            ("Y", "[Total]"),
            ("Tooltips", "Sum(Sales[Amount])"),
        ])
    );
    assert_eq!(h.state().sent.last().map(|c| c.id), Some("visual.bind"));

    // a well's field onto another well: moved (one command)
    let (from, to) = (center(&h, &item(&h, "Amount", "Tooltips")), center(&h, "Y-axis"));
    drag(&mut h, from, to);
    assert_eq!(h.state().sent.last().map(|c| c.id), Some("visual.move_field"));
    assert_eq!(
        fields(&h, &chart),
        pairs(&[
            ("Category", "Sales[Category]"),
            ("Y", "Sum(Sales[Amount])"),
            ("Y", "[Total]"),
        ]),
        "dropped on the caption: first in the well"
    );

    // reorder inside the well: [Total] above
    let total = h.get_by_label("Total in Y-axis").rect();
    let sum = h.get_by_label(&item(&h, "Amount", "Y-axis")).rect();
    drag(&mut h, total.center(), Pos2::new(sum.center().x, sum.min.y + 2.0));
    assert_eq!(
        fields(&h, &chart)[1..],
        pairs(&[("Y", "[Total]"), ("Y", "Sum(Sales[Amount])")])[..]
    );

    // the aggregation of a column: Average
    let agg = label_with(&h, egui::accesskit::Role::ComboBox, &["Summarize", "Amount"]);
    h.get_by_label(&agg).click();
    steps(&mut h, 3);
    h.get_by_label("Average").click();
    steps(&mut h, 4);
    assert_eq!(fields(&h, &chart)[2], ("Y".into(), "Avg(Sales[Amount])".into()));

    // × removes it
    let label = label_with(&h, egui::accesskit::Role::Button, &["Remove", "Amount"]);
    h.get_by_label(&label).click();
    steps(&mut h, 4);
    assert_eq!(h.state().sent.last().map(|c| c.id), Some("visual.unbind"));
    assert_eq!(fields(&h, &chart).len(), 2);

    // a well's field dragged out (onto the Data pane): removed
    let (from, to) = (center(&h, "Total in Y-axis"), center(&h, "Amount"));
    drag(&mut h, from, to);
    assert_eq!(fields(&h, &chart), pairs(&[("Category", "Sales[Category]")]));

    // a field onto another visual on the canvas: bound to its default role, and selected
    let (from, to) = (center(&h, "Amount"), on_canvas(&h, &slicer));
    drag(&mut h, from, to);
    assert_eq!(
        fields(&h, &slicer),
        pairs(&[("Values", "Sales[Category]"), ("Values", "Sales[Amount]")])
    );
    assert_eq!(h.state().cmd.visual.as_ref(), Some(&slicer));

    // undo: one step back, the slicer as it was
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    steps(&mut h, 4);
    assert_eq!(fields(&h, &slicer), pairs(&[("Values", "Sales[Category]")]));
}

/// A field dropped on a full well, or on a visual whose only well is full, takes the place of the one there, and one
/// undo brings it back (G1345).
#[test]
fn a_field_dropped_on_a_full_well_takes_the_place_of_the_one_there() {
    let mut h = open(false);
    let card = visual_named(&h, "card");
    select(&mut h, &card);
    expand_sales(&mut h);
    let sum = pairs(&[("Values", "Sum(Sales[Amount])")]);
    for onto_the_page in [false, true] {
        let to = match onto_the_page {
            true => on_canvas(&h, &card),
            false => center(&h, "Total in Fields"),
        };
        let from = center(&h, "Amount");
        drag(&mut h, from, to);
        assert_eq!(fields(&h, &card), sum, "{:?}", h.state().status);
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        steps(&mut h, 4);
        assert_eq!(fields(&h, &card), pairs(&[("Values", "[Total]")]));
    }
}

/// Escape closes the menu of a well and keeps the visual selected; pressed again, it lets go of it (G1345).
#[test]
fn escape_closes_the_menu_of_a_well_and_no_more() {
    let mut h = open(false);
    let chart = visual_named(&h, "clusteredColumnChart");
    select(&mut h, &chart);
    let at = center(&h, "Total in Y-axis");
    super::backstage_tests::right_click(&mut h, at);
    steps(&mut h, 2);
    assert!(h.query_by_label("Remove field").is_some());
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(h.query_by_label("Remove field").is_none());
    assert_eq!(h.state().cmd.visual.as_ref(), Some(&chart));
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    assert_eq!(h.state().cmd.visual, None);
}

/// An axis with a moment for each row offers the day and the month; one click shows the days, one undo brings the
/// moments back. Dates without a time offer nothing (G1345).
#[test]
fn an_axis_of_moments_offers_the_day_and_the_month() {
    let session = |step: i64| {
        move || {
            let mut s = Session::new();
            let m = format!(
                "let n = List.Numbers(0, 400), rows = List.Transform(n, each {{#datetime(2024, 1, 1, 0, 0, 0) + \
                 #duration(0, 0, _ * {step}, 0), 1}}) in #table(type table [At = datetime, Fare = number], rows)"
            );
            for (id, p) in [
                ("model.new", json!({"name": "Trips"})),
                (
                    "table.add",
                    json!({"name": "Trips", "partition": {"source_type": "m", "expression": m}}),
                ),
                (
                    "column.add",
                    json!({"table": "Trips", "name": "At", "data_type": "dateTime"}),
                ),
                (
                    "column.add",
                    json!({"table": "Trips", "name": "Fare", "data_type": "double"}),
                ),
                ("report.new", json!({})),
            ] {
                s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
            }
            let page = s.report.as_ref().unwrap().pages[0].name.clone();
            let fields = json!([{"role": "Category", "field": "Trips[At]"}, {"role": "Y", "field": "Sum(Trips[Fare])"}]);
            let p = json!({"page": page, "visual_type": "lineChart", "x": 0, "y": 0, "width": 400,
                           "height": 300, "fields": fields});
            s.execute("visual.add", &p).unwrap();
            s
        }
    };
    let shown = |step: i64| {
        let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session(step))).with_sync_render();
        app.open_path(Path::new("trips.pbip"));
        let mut h = harness(app, (1400.0, 860.0));
        steps(&mut h, 8);
        let chart = visual_named(&h, "lineChart");
        select(&mut h, &chart);
        steps(&mut h, 4);
        (h, chart)
    };
    let (mut h, chart) = shown(7);
    h.get_by_label("400 different moments: show by");
    h.get_by_label("Month");
    h.get_by_label("Day").click();
    steps(&mut h, 5);
    assert_eq!(
        fields(&h, &chart)[0].1,
        "Trips[At (day)]",
        "{:?}",
        h.state().error
    );
    assert!(h.query_by_label_contains("different moments").is_none());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    steps(&mut h, 5);
    assert_eq!(fields(&h, &chart)[0].1, "Trips[At]");
    h.get_by_label("Keep them").click();
    steps(&mut h, 3);
    assert!(h.query_by_label_contains("different moments").is_none());
    // the field's menu has it all the same
    let at = center(&h, "At in X-axis");
    super::backstage_tests::right_click(&mut h, at);
    steps(&mut h, 2);
    assert!(h.query_by_label_contains("Show dates by").is_some());

    let (h, _) = shown(24 * 60);
    assert!(h.query_by_label_contains("different moments").is_none());
}

#[test]
fn the_box_of_a_field_adds_it_to_the_default_role_and_removes_it() {
    let mut h = open(false);
    let chart = visual_named(&h, "clusteredColumnChart");
    select(&mut h, &chart);
    expand_sales(&mut h);
    // bound: checked
    let node = h.get_by_label("Category");
    assert_eq!(
        node.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    h.get_by_label("Category").click();
    steps(&mut h, 4);
    assert_eq!(fields(&h, &chart), pairs(&[("Y", "[Total]")]));
    h.get_by_label("Category").click();
    steps(&mut h, 4);
    assert_eq!(
        fields(&h, &chart),
        pairs(&[("Y", "[Total]"), ("Category", "Sales[Category]")])
    );
    // a number column: summarized into the values
    h.get_by_label("Amount").click();
    steps(&mut h, 4);
    assert!(fields(&h, &chart).contains(&("Y".into(), "Sum(Sales[Amount])".into())));
}

#[test]
fn the_type_picker_changes_the_type_and_undo_restores_it() {
    let mut h = open(false);
    let chart = visual_named(&h, "clusteredColumnChart");
    select(&mut h, &chart);
    // the gallery's cell of the type (Desktop's grid of icons)
    let shown = "Matrix";
    h.get_by_label(shown).click();
    steps(&mut h, 4);
    let ty = |h: &Harness<'_, App>| {
        h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == chart.visual.as_str())
            .unwrap()["type"]
            .clone()
    };
    assert_eq!(ty(&h), "pivotTable");
    assert_eq!(
        fields(&h, &chart),
        pairs(&[("Rows", "Sales[Category]"), ("Values", "[Total]")])
    );
    h.get_by_label("Rows");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    steps(&mut h, 4);
    assert_eq!(ty(&h), "clusteredColumnChart");
}

/// The label the gallery gives a type: BIcraft's name for the common ones, the catalog's
/// display name otherwise.
fn gallery_label(t: &Value) -> String {
    let name = t["name"].as_str().unwrap_or("");
    crate::panes::type_label(name, crate::i18n::Lang::En)
        .map(str::to_string)
        .or_else(|| {
            t["display_name"]
                .as_str()
                .filter(|d| !d.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| name.to_string())
}

/// The Visualizations pane's gallery, as Desktop draws it: a cell for every built-in type that
/// takes fields, the selected visual's type marked, and a click on a cell adding that visual when
/// nothing is selected.
#[test]
fn the_gallery_lists_every_built_in_type_and_adds_a_visual() {
    let mut h = open(false);
    let types = h.state().loaded.as_ref().unwrap().snap["report"]["visual_types"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(types.len() >= 20, "the catalog lists the built-in types");
    for t in &types {
        let label = gallery_label(t);
        assert!(h.query_by_label(&label).is_some(), "no gallery cell for {label}");
    }
    // nothing selected: a cell makes that visual, off the others (the page has no room for one of Desktop's
    // default size, which `new_visual_adds_a_selected_chart_on_a_free_place` checks)
    let before = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"]
        .as_array()
        .map_or(0, Vec::len);
    h.get_by_label("Card").click();
    steps(&mut h, 5);
    assert_eq!(h.state().sent.last().map(|c| c.id), Some("visual.add"));
    let page = &h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0];
    let visuals = page["visuals"].as_array().cloned().unwrap_or_default();
    assert_eq!(visuals.len(), before + 1);
    let made = visuals.last().unwrap();
    assert_eq!(made["type"], "card");
    let rect = |v: &Value| {
        let n = |k: &str| v[k].as_f64().unwrap() as f32;
        egui::Rect::from_min_size(egui::pos2(n("x"), n("y")), egui::vec2(n("width"), n("height")))
    };
    assert!(rect(made).width() >= 200.0 && rect(made).height() >= 150.0);
    for v in &visuals[..before] {
        assert!(!rect(v).intersects(rect(made)), "over {v}");
    }
    assert!(h.state().cmd.visual.is_some(), "the new visual is the selection");
}

/// The gallery's cells keep a fixed size a little larger than their icon, tight as Desktop's
/// grid, whatever the pane's width: a wider pane fits more cells a row, not wider cells.
#[test]
fn the_gallery_cells_are_tight() {
    let h = open(false);
    let a = h.get_by_label("Card").rect();
    assert!(a.width() <= 32.0 && a.height() <= 30.0, "cell {a:?}");
    // cells of a row are whole cells apart (cell and gap), not a fifth of the pane each
    let b = h.get_by_label("Matrix").rect();
    let c = h.get_by_label("Table").rect();
    if (b.center().y - c.center().y).abs() < 1.0 {
        let dx = (b.center().x - c.center().x).abs();
        assert!((dx / 32.0 - (dx / 32.0).round()).abs() < 0.05, "{b:?} {c:?}");
    }
}

/// Every type of the gallery shows the data wells the model gives it: one caption per role of the
/// type, and the note when the type takes no field (the per-visual options the pane offers).
#[test]
fn every_visual_type_shows_its_data_wells() {
    let mut h = open(false);
    let chart = visual_named(&h, "clusteredColumnChart");
    select(&mut h, &chart);
    let types = h.state().loaded.as_ref().unwrap().snap["report"]["visual_types"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(types.len() >= 20);
    for t in &types {
        let name = t["name"].as_str().unwrap_or("").to_string();
        h.state_mut().run(
            crate::actions::Call {
                id: "visual.set_type",
                params: json!({"page": chart.page, "visual": chart.visual, "visual_type": name}),
            },
            crate::app::Then::Nothing,
        );
        steps(&mut h, 4);
        let snap = h.state().loaded.as_ref().unwrap().snap.clone();
        let Some(v) = snap["report"]["pages"][0]["visuals"]
            .as_array()
            .and_then(|a| a.iter().find(|v| v["name"] == chart.visual.as_str()))
            .cloned()
        else {
            panic!("{name}: the visual is gone");
        };
        assert_eq!(v["type"], name, "the gallery switched the type");
        let roles: Vec<String> = v["roles"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|r| r["name"].as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        if roles.is_empty() {
            assert!(
                h.query_by_label("This visual takes no fields.").is_some(),
                "{name}: the pane says a type with no role takes no field"
            );
            continue;
        }
        for role in &roles {
            let cap = crate::panes::caption(&name, role, crate::i18n::Lang::En);
            assert!(
                h.query_all_by_label(&cap).count() >= 1,
                "{name}: no `{cap}` well for role `{role}`"
            );
        }
    }
}

#[test]
fn the_panes_collapse_and_keep_their_state() {
    let mut h = open(false);
    h.get_by_label("Collapse the Data pane").click();
    steps(&mut h, 3);
    assert!(!h.state().prefs.panes.data);
    assert!(h.query_by_label("Sales").is_none());
    h.get_by_label("Collapse the Visualizations pane").click();
    steps(&mut h, 3);
    assert!(!h.state().prefs.panes.build);
    // both closed panes share one rail at the window's edge, one icon each (not one strip each)
    let (data, build) = (
        h.get_by_label("Open the Data pane").rect(),
        h.get_by_label("Open the Visualizations pane").rect(),
    );
    assert!((data.left() - build.left()).abs() <= 1.0, "{data:?} {build:?}");
    assert!(build.top() > data.top(), "{data:?} {build:?}");
    h.get_by_label("Open the Data pane").click();
    steps(&mut h, 3);
    assert!(h.state().prefs.panes.data);
    h.get_by_label("Sales");
    let kept = crate::prefs::Prefs::from_json(&h.state().prefs.to_json());
    assert!(kept.panes.data && !kept.panes.build);
}

#[test]
fn a_reader_sees_read_only_panes() {
    let mut h = open(true);
    let chart = visual_named(&h, "clusteredColumnChart");
    select(&mut h, &chart);
    expand_sales(&mut h);
    let sent = h.state().sent.len();
    // the box is disabled, × absent, the type picker greyed
    assert!(h.get_by_label("Category").accesskit_node().is_disabled());
    assert!(h.get_all_by_role(egui::accesskit::Role::Button).all(|n| {
        !n.accesskit_node()
            .label()
            .is_some_and(|l| l.starts_with("Remove"))
    }));
    h.get_by_label("Category").click();
    steps(&mut h, 3);
    // dragging does nothing
    let (from, to) = (center(&h, "Amount"), center(&h, "Tooltips"));
    drag(&mut h, from, to);
    let (from, to) = (center(&h, "Total in Y-axis"), center(&h, "Amount"));
    drag(&mut h, from, to);
    assert_eq!(h.state().sent.len(), sent, "a reader sends no command");
    assert_eq!(
        fields(&h, &chart),
        pairs(&[("Category", "Sales[Category]"), ("Y", "[Total]")])
    );
}

/// The panes draw the same frames in the desktop and the browser shells: nothing selected, then
/// a chart selected, light and dark.
#[test]
fn the_panes_draw_the_same_frames_in_both_shells() {
    let snap = shop_snapshot();
    let pick = |ty: &str| -> VisualSel {
        let page = &snap.snap["report"]["pages"][0];
        let v = page["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["type"] == ty)
            .unwrap();
        VisualSel {
            page: page["name"].as_str().unwrap().into(),
            visual: v["name"].as_str().unwrap().into(),
        }
    };
    for dark in [false, true] {
        let mut desktop = shell_app(Caps::DESKTOP, &snap, "en-US");
        let mut browser = shell_app(Caps::BROWSER, &snap, "en-US");
        for sel in [None, Some(pick("clusteredColumnChart")), Some(pick("slicer"))] {
            for h in [&mut desktop, &mut browser] {
                if dark {
                    h.state_mut().set_theme(crate::theme::Brightness::Dark);
                }
                h.state_mut().cmd.visual = sel.clone();
                h.state_mut().panes.open.insert("t:Sales".into());
                steps(h, 3);
            }
            assert!(
                desktop.query_by_label("Total").is_some(),
                "the Data pane lists Sales"
            );
            let (a, b) = (frame(&desktop), frame(&browser));
            assert!(a.0 == b.0, "dark {dark} {sel:?}: the meshes differ");
            assert!(a.1 == b.1, "dark {dark} {sel:?}: the font atlases differ");
        }
    }
}

/// Damaged snapshots (no roles, odd fields, missing names) never break the panes.
#[test]
fn damaged_snapshots_never_break_the_panes() {
    for snap in [
        json!({"report": {"pages": [{"name": "p", "visuals": [
            {"name": "v", "type": "x", "fields": [{"role": 3}, {"kind": "other"}, {"role": "R", "text": 1}],
             "roles": [{"name": null}, {"name": "R", "kind": 7, "max": -1}]}]}]},
               "model": {"tables": [{"name": "T", "columns": [{"name": 1}, {}], "measures": "x",
                                      "hierarchy_levels": [{"name": "H", "levels": [{"column": 3}]}]}]}}),
        json!({"report": {"pages": [{"name": "p", "visuals": [{"name": "v"}]}]}, "model": null}),
        json!({"report": {}, "model": {"tables": 4}}),
    ] {
        let mut app = App::new("en-US", fixed(Caps::DESKTOP, None));
        app.loaded = Some(loaded(snap));
        app.cmd.visual = Some(VisualSel {
            page: "p".into(),
            visual: "v".into(),
        });
        app.panes.open.insert("t:T".into());
        app.panes.show_hidden = true;
        let mut h = harness(app, (1200.0, 700.0));
        steps(&mut h, 4);
        h.state_mut().panes.search = "h".into();
        steps(&mut h, 2);
    }
    let _: Option<Value> = None;
}

/// A table of the Data pane unrolls on a real pointer click (press and release on its row, as a
/// mouse does), and rolls up on a second one.
#[test]
fn a_mouse_click_unrolls_a_table_of_the_data_pane() {
    let mut h = open(false);
    assert!(h.query_by_label("Amount").is_none(), "Sales starts rolled up");
    let at = center(&h, "Sales");
    for round in 0..2 {
        h.hover_at(at);
        h.step();
        for pressed in [true, false] {
            h.event(Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            h.step();
        }
        steps(&mut h, 3);
        assert_eq!(
            h.query_by_label("Amount").is_some(),
            round == 0,
            "after click {round}: open = {:?}",
            h.state().panes.open
        );
        steps(&mut h, 40);
    }
}

/// A hidden table and a table whose fields are all hidden are left out of the Data pane (nothing
/// to unroll, as in Desktop); a link at the end shows them.
#[test]
fn tables_with_nothing_visible_are_left_out_and_one_click_shows_them() {
    let mut h = open(false);
    assert!(h.query_by_label("Sales").is_some());
    h.state_mut().run(
        crate::actions::Call {
            id: "table.set",
            params: json!({"name": "Sales", "hidden": true}),
        },
        crate::app::Then::Nothing,
    );
    for _ in 0..200 {
        h.step();
        if h.state().calls_pending() == 0 && h.query_by_label("Sales").is_none() {
            break;
        }
    }
    assert!(
        h.query_by_label("Sales").is_none(),
        "the hidden table is left out: error {:?}, hidden {:?}",
        h.state().error,
        h.state()
            .loaded
            .as_ref()
            .map(|l| l.snap.pointer("/model/tables/0/hidden").cloned())
    );
    h.get_by_label("Show hidden tables (1)").click();
    steps(&mut h, 3);
    assert!(h.state().panes.show_hidden);
    assert!(h.query_by_label("Sales").is_some(), "shown again");
}

/// The status bar's Actual size shows the page at 100 % (one report pixel per point, the sharpest
/// text on a 100 % screen), and Fit page fits it again.
#[test]
fn actual_size_shows_the_page_at_one_hundred_percent() {
    use crate::app::ViewZoom;
    let mut h = open(false);
    let fitted = h.state().placed.unwrap().zoom;
    assert!((fitted - 1.0).abs() > 0.01, "the page starts fitted ({fitted})");
    h.get_by_label("Actual size").click();
    steps(&mut h, 4);
    assert_eq!(h.state().view_zoom, Some(ViewZoom::Actual));
    assert_eq!(h.state().placed.unwrap().zoom, 1.0);
    h.get_by_label("Fit page").click();
    steps(&mut h, 4);
    assert_eq!(h.state().view_zoom, Some(ViewZoom::FitPage));
    assert!((h.state().placed.unwrap().zoom - fitted).abs() < 1e-3);
}

/// Runs `id` on the session and waits for its snapshot.
fn run_and_wait(h: &mut Harness<'_, App>, id: &'static str, params: Value) {
    h.state_mut()
        .run(crate::actions::Call { id, params }, crate::app::Then::Nothing);
    for _ in 0..200 {
        h.step();
        if h.state().calls_pending() == 0 {
            break;
        }
    }
    steps(h, 3);
}

/// The open menu's Delete from model: the form of `id` opens (it asks first), prefilled with the
/// object of row `row`; running it sends the command, whose params come back.
fn delete_from_model(h: &mut Harness<'_, App>, row: &str, id: &str) -> Value {
    h.get_by_label("Delete from model").click();
    steps(h, 3);
    let form = h.state().form.as_ref().expect("Delete from model opens the form");
    assert_eq!(form.id, id);
    assert_eq!(form.prefill.get("name"), Some(&json!(row)));
    crate::form::run(h.state_mut());
    for _ in 0..200 {
        h.step();
        if h.state().calls_pending() == 0 {
            break;
        }
    }
    // the form keeps its answer on screen: closed, the pane is read alone
    h.state_mut().form = None;
    steps(h, 3);
    let c = h.state().sent.iter().rev().find(|c| c.id == id).cloned();
    c.map(|c| c.params)
        .unwrap_or_else(|| panic!("`{id}` was not sent"))
}

/// A right click on the Data pane's row `row`, its menu's items then read.
fn data_menu(h: &mut Harness<'_, App>, row: &str) {
    let at = h
        .get_all_by_label(row)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .unwrap_or_else(|| panic!("no row `{row}`"));
    super::backstage_tests::right_click(h, at.center());
    steps(h, 2);
}

/// The Data pane's menus (G127): a measure's and a column's Delete from model run their
/// `*.remove`; a table's menu adds New column and Mark as date table (its dialog), and a calculated table's leaves out Incremental refresh, which filters a query.
#[test]
fn the_data_pane_menus_delete_add_columns_and_mark_date_tables() {
    let mut h = open(false);
    run_and_wait(
        &mut h,
        "measure.add",
        json!({"table": "Sales", "name": "Spare", "expression": "1"}),
    );
    run_and_wait(
        &mut h,
        "table.add",
        json!({"name": "Calc", "partition": {"source_type": "calculated", "expression": "ROW(\"X\", 1)"}}),
    );
    expand_sales(&mut h);
    // a measure: Delete from model
    data_menu(&mut h, "Spare");
    let sent = delete_from_model(&mut h, "Spare", "measure.remove");
    assert_eq!(sent.get("name"), Some(&json!("Spare")));
    assert!(sent.get("table").is_none(), "a measure is named alone");
    assert!(h.query_by_label("Spare").is_none(), "the measure is gone");
    // a table of Power Query: Incremental refresh is offered, with New column and Mark as date table
    data_menu(&mut h, "Sales");
    for item in [
        "New column",
        "Delete from model",
        "Mark as date table",
        "Incremental refresh",
    ] {
        assert!(h.query_by_label(item).is_some(), "Sales' menu: {item}");
    }
    h.get_by_label("Mark as date table").click();
    steps(&mut h, 4);
    let d = h.state().cmd.mark_date.as_ref().expect("its dialog");
    assert_eq!(d.table, "Sales");
    h.state_mut().cmd.mark_date = None;
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    // a calculated table: no Incremental refresh
    data_menu(&mut h, "Calc");
    assert!(h.query_by_label("New column").is_some());
    assert!(h.query_by_label("Delete from model").is_some());
    assert!(
        h.query_by_label("Incremental refresh").is_none(),
        "not on a calculated table"
    );
    let sent = delete_from_model(&mut h, "Calc", "table.remove");
    assert_eq!(sent.get("name"), Some(&json!("Calc")));
    assert!(h.query_by_label("Calc").is_none(), "the table is gone");
}

/// Shift+F10 on the focused node labelled `label`: its menu opens.
fn shift_f10(h: &mut Harness<'_, App>, label: &str) {
    h.get_all_by_label(label)
        .max_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x))
        .unwrap_or_else(|| panic!("no node `{label}`"))
        .focus();
    steps(h, 2);
    for pressed in [true, false] {
        h.event_modifiers(
            Event::Key {
                key: Key::F10,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::SHIFT,
            },
            Modifiers::SHIFT,
        );
        h.step();
    }
    steps(h, 3);
}

/// The last call sent with id `id`, waited for.
fn sent_last(h: &mut Harness<'_, App>, id: &str) -> Value {
    for _ in 0..200 {
        h.step();
        if h.state().calls_pending() == 0 {
            break;
        }
    }
    steps(h, 3);
    let c = h.state().sent.iter().rev().find(|c| c.id == id).cloned();
    c.map(|c| c.params)
        .unwrap_or_else(|| panic!("`{id}` was not sent"))
}

/// The first page's filter cards: (field, how created).
fn page_cards(h: &Harness<'_, App>) -> Vec<(String, String)> {
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    snap["report"]["pages"][0]["filters"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|c| {
            (
                c["field"].as_str().unwrap_or("").to_string(),
                c["how_created"].as_str().unwrap_or("").to_string(),
            )
        })
        .collect()
}

/// A Data pane field's Add to filters (G166): a column goes to the page shown (an empty card),
/// to every page or to the selected visual; a measure only to the visual, greyed while none is
/// selected. A column's Add to drillthrough adds it to the page shown, which becomes a
/// drillthrough page, and is greyed there once the page drills through on it.
#[test]
fn the_data_pane_adds_a_field_to_filters_and_to_drillthrough() {
    let mut h = open(false);
    expand_sales(&mut h);
    let page = visual_named(&h, "card").page;
    // a column: This page, from the keyboard
    shift_f10(&mut h, "Category");
    h.get_by_label("Add to filters").click();
    steps(&mut h, 3);
    assert!(
        h.get_by_label("This visual").accesskit_node().is_disabled(),
        "no visual selected"
    );
    h.get_by_label("This page").click();
    let p = sent_last(&mut h, "page.filter");
    assert_eq!(p, json!({"page": page, "field": "Sales[Category]"}));
    assert!(
        page_cards(&h).iter().any(|(f, _)| f == "Sales[Category]"),
        "the page has a card on the column: {:?}",
        page_cards(&h)
    );
    // All pages
    data_menu(&mut h, "Category");
    h.get_by_label("Add to filters").click();
    steps(&mut h, 3);
    h.get_by_label("All pages").click();
    assert_eq!(
        sent_last(&mut h, "report.filter"),
        json!({"field": "Sales[Category]"})
    );
    // a measure: the selected visual only
    let chart = visual_named(&h, "clusteredColumnChart");
    select(&mut h, &chart);
    data_menu(&mut h, "Total");
    h.get_by_label("Add to filters").click();
    steps(&mut h, 3);
    assert!(
        h.query_by_label("This page").is_none(),
        "a measure filters a visual"
    );
    assert!(h.query_by_label("Add to drillthrough").is_none());
    h.get_by_label("This visual").click();
    assert_eq!(
        sent_last(&mut h, "visual.filter"),
        json!({"page": chart.page, "visual": chart.visual, "field": "[Total]"})
    );
    // Add to drillthrough: the page shown becomes a drillthrough page on Sales[Amount]
    data_menu(&mut h, "Amount");
    h.get_by_label("Add to drillthrough").click();
    steps(&mut h, 3);
    let this = label_with(&h, egui::accesskit::Role::Button, &["(this page)"]);
    h.get_by_label(&this).click();
    let p = sent_last(&mut h, "page.set_type");
    assert_eq!(
        p,
        json!({"page": page, "type": "drillthrough", "fields": ["Sales[Amount]"]})
    );
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    assert_eq!(snap["report"]["pages"][0]["page_type"], "drillthrough");
    assert!(
        page_cards(&h).contains(&("Sales[Amount]".into(), "Drillthrough".into())),
        "{:?}",
        page_cards(&h)
    );
    data_menu(&mut h, "Amount");
    h.get_by_label("Add to drillthrough").click();
    steps(&mut h, 3);
    let this = label_with(&h, egui::accesskit::Role::Button, &["(this page)"]);
    assert!(
        h.get_by_label(&this).accesskit_node().is_disabled(),
        "the page drills through on the column already"
    );
}

/// A Data pane table's Unhide all shows its hidden columns and measures again, in one command so
/// one Undo hides them both again (G190), Collapse all and Expand all fold and unfold the pane's
/// tree, and Edit query opens the Power Query editor on the table's query (G166); the menu opens
/// by right click and by Shift+F10.
#[test]
fn the_data_pane_table_menu_unhides_all_folds_the_tree_and_edits_the_query() {
    let mut h = open(false);
    run_and_wait(
        &mut h,
        "column.set",
        json!({"table": "Sales", "name": "Amount", "hidden": true}),
    );
    run_and_wait(
        &mut h,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "hidden": true}),
    );
    h.get_by_label("Sales").click();
    steps(&mut h, 3);
    assert!(h.query_by_label("Category").is_some(), "Sales is unrolled");
    assert!(
        h.query_by_label("Total").is_none(),
        "hidden measures are left out"
    );
    let sent = h.state().sent.len();
    data_menu(&mut h, "Sales");
    h.get_by_label("Unhide all").click();
    let p = sent_last(&mut h, "model.set_properties");
    assert_eq!(h.state().sent.len(), sent + 1, "one command");
    assert_eq!(p["props"], json!({"hidden": false}));
    let hidden = |h: &Harness<'_, App>, kind: &str, name: &str| {
        let snap = h.state().loaded.as_ref().unwrap().snap.clone();
        snap["model"]["tables"][0][kind]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["name"] == name)
            .map(|o| o["hidden"].clone())
    };
    assert_eq!(hidden(&h, "columns", "Amount"), Some(json!(false)));
    assert_eq!(hidden(&h, "measures", "Total"), Some(json!(false)));
    assert!(h.query_by_label("Amount").is_some(), "the column is listed again");
    // one Undo hides both again; Redo shows them
    run_and_wait(&mut h, "edit.undo", json!({}));
    assert_eq!(hidden(&h, "columns", "Amount"), Some(json!(true)));
    assert_eq!(hidden(&h, "measures", "Total"), Some(json!(true)));
    run_and_wait(&mut h, "edit.redo", json!({}));
    assert_eq!(hidden(&h, "measures", "Total"), Some(json!(false)));
    // nothing left hidden: no Unhide all
    data_menu(&mut h, "Sales");
    assert!(h.query_by_label("Unhide all").is_none());
    h.get_by_label("Collapse all").click();
    steps(&mut h, 3);
    assert!(h.state().panes.open.is_empty());
    assert!(h.query_by_label("Amount").is_none(), "the tree is folded");
    shift_f10(&mut h, "Sales");
    h.get_by_label("Expand all").click();
    steps(&mut h, 3);
    assert!(h.state().panes.open.contains("t:Sales"));
    assert!(h.query_by_label("Amount").is_some(), "the tree is unfolded");
    data_menu(&mut h, "Sales");
    h.get_by_label("Edit query").click();
    let on_sales = |a: &App| {
        a.cmd.pq.as_ref().is_some_and(|e| {
            e.selected
                .and_then(|i| e.queries.get(i))
                .is_some_and(|q| q.name == "Sales")
        })
    };
    for _ in 0..200 {
        h.step();
        if on_sales(h.state()) {
            break;
        }
    }
    assert!(
        on_sales(h.state()),
        "the Power Query editor opens on Sales' query"
    );
}

/// A table's value in its well: Conditional formatting opens the dialog on that series, in the
/// Format visual tab; on a chart the item is greyed (its formats are the Format pane's fx
/// buttons); New quick measure opens the quick measure dialog with the field as its base (G166).
#[test]
fn the_well_menu_opens_conditional_formatting_and_a_quick_measure() {
    let mut h = open(false);
    let page = visual_named(&h, "card").page;
    run_and_wait(
        &mut h,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 900, "y": 20, "width": 300,
               "height": 200, "fields": [{"role": "Values", "field": "Sales[Category]"},
                                         {"role": "Values", "field": "[Total]"}]}),
    );
    let table = visual_named(&h, "tableEx");
    select(&mut h, &table);
    let total = item(&h, "Total", "Columns");
    let at = center(&h, &total);
    super::backstage_tests::right_click(&mut h, at);
    steps(&mut h, 2);
    h.get_by_label("Conditional formatting").click();
    steps(&mut h, 3);
    h.get_by_label("Background color").click();
    for _ in 0..100 {
        h.step();
        if h.state().panes.format.cf.is_some() {
            break;
        }
    }
    assert_eq!(h.state().panes.format.tab, crate::format_pane::Tab::Format);
    let d = h
        .state()
        .panes
        .format
        .cf
        .as_ref()
        .expect("the conditional formatting dialog opens");
    assert_eq!((d.target, d.series.as_str()), ("background", "[Total]"));
    h.state_mut().panes.format.cf = None;
    h.state_mut().panes.format.tab = crate::format_pane::Tab::Build;
    steps(&mut h, 3);
    // New quick measure, from the keyboard
    let total = item(&h, "Total", "Columns");
    shift_f10(&mut h, &total);
    h.get_by_label("New quick measure").click();
    steps(&mut h, 3);
    let q = h
        .state()
        .cmd
        .quick
        .as_ref()
        .expect("the quick measure dialog opens");
    assert_eq!(q.fields.get("base"), Some(&json!("[Total]")));
    h.state_mut().cmd.quick = None;
    steps(&mut h, 2);
    // a chart's value: greyed
    let chart = visual_named(&h, "clusteredColumnChart");
    select(&mut h, &chart);
    let y = label_with(&h, egui::accesskit::Role::Button, &["Total", " in "]);
    let at = center(&h, &y);
    super::backstage_tests::right_click(&mut h, at);
    steps(&mut h, 2);
    assert!(
        h.get_by_label("Conditional formatting")
            .accesskit_node()
            .is_disabled()
    );
}

/// Properties on a table, a column and a measure of the Data pane (G166): the Model view, with
/// the object selected alone and its Properties pane on it; by right click and Shift+F10.
#[test]
fn the_data_pane_properties_show_the_object_in_the_model_view() {
    use crate::model_view::Sel;
    let mut h = open(false);
    let properties = |h: &mut Harness<'_, App>| {
        h.get_all_by_label("Properties")
            .max_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
            .expect("the menu's Properties")
            .click();
        steps(h, 4);
    };
    let back = |h: &mut Harness<'_, App>| {
        h.state_mut().show_tab(crate::app::Tab::Report);
        steps(h, 4);
    };
    data_menu(&mut h, "Sales");
    properties(&mut h);
    assert_eq!(h.state().tab, crate::app::Tab::Model);
    assert_eq!(h.state().model_view.selection(), [Sel::Table("Sales".into())]);
    back(&mut h);
    h.get_by_label("Sales").click();
    steps(&mut h, 3);
    shift_f10(&mut h, "Category");
    properties(&mut h);
    assert_eq!(h.state().tab, crate::app::Tab::Model);
    assert_eq!(
        h.state().model_view.selection(),
        [Sel::Column {
            table: "Sales".into(),
            name: "Category".into()
        }]
    );
    back(&mut h);
    data_menu(&mut h, "Total");
    properties(&mut h);
    assert_eq!(
        h.state().model_view.selection(),
        [Sel::Measure {
            table: "Sales".into(),
            name: "Total".into()
        }]
    );
}

/// A display folder's menu in the Data pane (G166): Rename opens a name field in the tree
/// (Escape cancels, Enter renames: every object inside follows, its subfolders too), Unhide all
/// shows its hidden objects in one `model.set_properties` (one undo step, G190), Delete folder
/// moves its objects up to where it was (the table's root here; one `column.set` or `measure.set`
/// per object); by right click and by Shift+F10.
#[test]
fn the_data_pane_folder_menu_renames_unhides_and_deletes_the_folder() {
    let mut h = open(false);
    run_and_wait(
        &mut h,
        "column.set",
        json!({"table": "Sales", "name": "Amount", "display_folder": "Money"}),
    );
    run_and_wait(
        &mut h,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "display_folder": "Money\\Raw", "hidden": true}),
    );
    h.get_by_label("Sales").click();
    steps(&mut h, 3);
    let folder = |h: &Harness<'_, App>, kind: &str, name: &str| -> Value {
        let snap = h.state().loaded.as_ref().unwrap().snap.clone();
        snap["model"]["tables"][0][kind]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["name"] == name)
            .map(|o| o["display_folder"].clone())
            .unwrap_or(Value::Null)
    };
    let field = |h: &Harness<'_, App>| {
        h.query_by(|n| {
            n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some("Folder name")
        })
        .is_some()
    };
    // Rename, then Escape: nothing sent
    data_menu(&mut h, "Money");
    h.get_by_label("Rename").click();
    steps(&mut h, 3);
    assert!(field(&h), "the name field is in the tree");
    let sent = h.state().sent.len();
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(!field(&h));
    assert_eq!(h.state().sent.len(), sent);
    // Rename from the keyboard, Enter: the folder's objects follow
    shift_f10(&mut h, "Money");
    h.get_by_label("Rename").click();
    steps(&mut h, 3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some("Folder name"))
        .type_text("Cash");
    steps(&mut h, 2);
    h.key_press(Key::Enter);
    let p = sent_last(&mut h, "measure.set");
    assert_eq!(p["display_folder"], "Cash\\Raw");
    let p = sent_last(&mut h, "column.set");
    assert_eq!(
        (&p["name"], &p["display_folder"]),
        (&json!("Amount"), &json!("Cash"))
    );
    assert_eq!(folder(&h, "columns", "Amount"), "Cash");
    assert_eq!(folder(&h, "measures", "Total"), "Cash\\Raw");
    // Unhide all: the hidden measure inside, and a hidden column put in the folder; one Undo
    // hides both again
    run_and_wait(
        &mut h,
        "column.set",
        json!({"table": "Sales", "name": "Category", "display_folder": "Cash", "hidden": true}),
    );
    let hidden = |h: &Harness<'_, App>, kind: &str, name: &str| {
        let snap = h.state().loaded.as_ref().unwrap().snap.clone();
        snap["model"]["tables"][0][kind]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["name"] == name)
            .map(|o| o["hidden"].clone())
    };
    data_menu(&mut h, "Cash");
    let sent = h.state().sent.len();
    h.get_by_label("Unhide all").click();
    let p = sent_last(&mut h, "model.set_properties");
    assert_eq!(h.state().sent.len(), sent + 1, "one command");
    assert_eq!(
        p["objects"],
        json!([{"table": "Sales", "column": "Category"}, {"table": "Sales", "measure": "Total"}])
    );
    assert_eq!(hidden(&h, "measures", "Total"), Some(json!(false)));
    assert_eq!(hidden(&h, "columns", "Category"), Some(json!(false)));
    run_and_wait(&mut h, "edit.undo", json!({}));
    assert_eq!(hidden(&h, "measures", "Total"), Some(json!(true)));
    assert_eq!(hidden(&h, "columns", "Category"), Some(json!(true)));
    run_and_wait(&mut h, "edit.redo", json!({}));
    // Delete folder: Amount to the table's root, Total's subfolder up a level
    data_menu(&mut h, "Cash");
    h.get_by_label("Delete folder").click();
    let _ = sent_last(&mut h, "measure.set");
    assert_eq!(folder(&h, "columns", "Amount"), Value::Null);
    assert_eq!(folder(&h, "measures", "Total"), "Raw");
}

/// A display folder's New measure (G190): the formula bar opens on a new measure, and its ✓
/// sends `measure.add` with the folder, so the measure is listed in it; by Shift+F10.
#[test]
fn a_display_folders_new_measure_goes_into_the_folder() {
    let mut h = open(false);
    run_and_wait(
        &mut h,
        "column.set",
        json!({"table": "Sales", "name": "Amount", "display_folder": "Money\\Raw"}),
    );
    h.get_by_label("Sales").click();
    steps(&mut h, 3);
    h.get_by_label("Money").click();
    steps(&mut h, 3);
    shift_f10(&mut h, "Raw");
    h.get_all_by_label("New measure").last().unwrap().click();
    steps(&mut h, 3);
    let t = h.state().formula.target.clone().expect("the bar is open");
    assert!(t.new && t.table == "Sales", "{t:?}");
    assert!(crate::formula::has_focus(&h.ctx), "the bar is focused");
    h.event(Event::Text("COUNTROWS(Sales)".into()));
    steps(&mut h, 2);
    h.key_press(Key::Enter);
    let p = sent_last(&mut h, "measure.add");
    assert_eq!(p["display_folder"], "Money\\Raw");
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let m = snap["model"]["tables"][0]["measures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == t.name)
        .cloned()
        .expect("the new measure");
    assert_eq!(m["display_folder"], "Money\\Raw");
    // Home's New measure puts the next one in no folder
    h.state_mut().formula.target = None;
    crate::ribbon::invoke(h.state_mut(), "measure.add", json!({"table": "Sales"}));
    steps(&mut h, 3);
    assert_eq!(h.state().formula.folder, None);
}

/// The display folder of `kind` (`columns`, `measures`) `name` of Sales, in the latest snapshot.
fn folder_in(h: &Harness<'_, App>, kind: &str, name: &str) -> Value {
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    snap["model"]["tables"][0][kind]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == name)
        .map(|o| o["display_folder"].clone())
        .unwrap_or(Value::Null)
}

/// The check box `label` of the open dialog.
fn tick(h: &mut Harness<'_, App>, label: &str) {
    // the dialog's (nearest its name field), not the Data pane's field box of the same name
    let field = h
        .get_by(|n| {
            n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some("Folder name")
        })
        .rect()
        .center();
    let at = h
        .get_all_by(|n| n.role() == egui::accesskit::Role::CheckBox && n.label().as_deref() == Some(label))
        .map(|n| n.rect().center())
        .min_by(|a, b| a.distance(field).total_cmp(&b.distance(field)))
        .unwrap_or_else(|| panic!("no check box `{label}`"));
    click_on(h, at);
    steps(h, 2);
}

/// A display folder's New folder (G190): a dialog asks for the name and the fields to put in
/// it; Create stays greyed until a field is ticked (an empty folder is never written), then
/// moves the fields ticked into `<folder>\<name>` with one `model.set_properties`, which one
/// Undo takes back.
#[test]
fn a_display_folders_new_folder_moves_the_fields_ticked_in_one_step() {
    let mut h = open(false);
    run_and_wait(
        &mut h,
        "column.set",
        json!({"table": "Sales", "name": "Amount", "display_folder": "Money"}),
    );
    h.get_by_label("Sales").click();
    steps(&mut h, 3);
    data_menu(&mut h, "Money");
    h.get_by_label("New folder").click();
    steps(&mut h, 3);
    let create = |h: &Harness<'_, App>| {
        h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some("Create"))
            .accesskit_node()
            .is_disabled()
    };
    h.get_by(|n| n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some("Folder name"))
        .type_text("Raw");
    steps(&mut h, 2);
    assert!(create(&h), "no field ticked: Create is greyed");
    h.get_by_label_contains("a display folder exists only through the fields in it");
    tick(&mut h, "Category");
    tick(&mut h, "Total");
    assert!(!create(&h));
    let sent = h.state().sent.len();
    h.get_by_label("Create").click();
    let p = sent_last(&mut h, "model.set_properties");
    assert_eq!(h.state().sent.len(), sent + 1, "one command");
    assert_eq!(p["props"]["display_folder"], "Money\\Raw");
    assert_eq!(
        p["objects"],
        json!([{"table": "Sales", "column": "Category"}, {"table": "Sales", "measure": "Total"}])
    );
    assert!(h.state().panes.folder_dialog.is_none(), "the dialog closed");
    assert_eq!(folder_in(&h, "columns", "Category"), "Money\\Raw");
    assert_eq!(folder_in(&h, "measures", "Total"), "Money\\Raw");
    run_and_wait(&mut h, "edit.undo", json!({}));
    assert_eq!(folder_in(&h, "columns", "Category"), Value::Null);
    assert_eq!(folder_in(&h, "measures", "Total"), Value::Null);
}

/// The Data view's and the Model view's Data panes list the display folders as the Report
/// view's does (G190), each with the same menu: Rename (a dialog there), New folder and Delete
/// folder run their commands.
#[test]
fn the_data_and_model_views_panes_list_display_folders_with_their_menu() {
    let mut h = open(false);
    run_and_wait(
        &mut h,
        "column.set",
        json!({"table": "Sales", "name": "Amount", "display_folder": "Money"}),
    );
    // the Data view: the table's columns under their folder
    h.get_by_label("Data view").click();
    for _ in 0..60 {
        h.step();
        if h.state().tab == crate::app::Tab::Data {
            break;
        }
    }
    steps(&mut h, 3);
    let sales = h
        .get_all_by_label("Sales")
        .map(|n| n.rect())
        .max_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .unwrap();
    click_on(&mut h, sales.center());
    let folder = h.get_by_label("Display folder Money").rect();
    let amount = h
        .get_all_by_label("Amount, column of Sales")
        .next()
        .expect("the column is listed")
        .rect();
    assert!(amount.min.y > folder.min.y, "the column under its folder");
    assert!(amount.min.x >= folder.min.x);
    super::backstage_tests::right_click(&mut h, folder.center());
    steps(&mut h, 2);
    for item in ["New measure", "New folder", "Delete folder", "Unhide all"] {
        // New measure is on the ribbon too
        assert!(h.query_all_by_label(item).count() >= 1, "{item}");
    }
    h.get_by_label("Rename").click();
    steps(&mut h, 3);
    assert!(h.state().panes.folder_dialog.as_ref().is_some_and(|d| d.rename));
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| n.role() == egui::accesskit::Role::TextInput && n.label().as_deref() == Some("Folder name"))
        .type_text("Cash");
    steps(&mut h, 2);
    h.get_by(|n| n.role() == egui::accesskit::Role::Button && n.label().as_deref() == Some("Rename"))
        .click();
    let p = sent_last(&mut h, "column.set");
    assert_eq!(
        (&p["name"], &p["display_folder"]),
        (&json!("Amount"), &json!("Cash"))
    );
    assert_eq!(folder_in(&h, "columns", "Amount"), "Cash");
    // the Model view: the folder in the Data tab's tree, its menu's Delete folder
    h.get_by_label("Model view").click();
    for _ in 0..60 {
        h.step();
        if h.state().tab == crate::app::Tab::Model {
            break;
        }
    }
    steps(&mut h, 3);
    let sales = h
        .get_all_by_label("Sales")
        .map(|n| n.rect())
        .max_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .unwrap();
    click_on(&mut h, sales.center());
    data_menu(&mut h, "Cash");
    h.get_by_label("New folder");
    h.get_by_label("Delete folder").click();
    let _ = sent_last(&mut h, "column.set");
    assert_eq!(folder_in(&h, "columns", "Amount"), Value::Null);
}

/// A plain click at `pos`.
fn click_on(h: &mut Harness<'_, App>, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    steps(h, 4);
}

/// A generated model of 200 tables of 25 columns and 25 measures each (10,000 fields), in display
/// folders, with one measure `Needle margin` deep in table T123's folders.
fn large_model() -> Value {
    let tables: Vec<Value> = (0..200)
        .map(|t| {
            let columns: Vec<Value> = (0..25)
                .map(|k| {
                    json!({"name": format!("Col {t:03} {k:02}"), "data_type": "string",
                                "display_folder": "Attributes\\Main"})
                })
                .collect();
            let measures: Vec<Value> = (0..25)
                .map(|k| {
                    let name = if t == 123 && k == 7 {
                        "Needle margin".to_string()
                    } else {
                        format!("Measure {t:03} {k:02}")
                    };
                    json!({"name": name, "display_folder": "KPIs\\Deep"})
                })
                .collect();
            json!({"name": format!("T{t:03}"), "columns": columns, "measures": measures})
        })
        .collect();
    json!({"revision": 1, "model": {"tables": tables}, "report": {"pages": [{"name": "p", "visuals": []}]}})
}

/// The Data pane of a large model (G222): frames without a keystroke do no work on its 10,000
/// fields, a keystroke filters them in one pass (the trees are built once per snapshot), a match
/// inside display folders opens its folders, and Enter or the Down arrow in the search box takes
/// the focus to the first match.
#[test]
fn the_data_pane_search_of_a_large_model_works_per_keystroke() {
    const FIELDS: u64 = 10_000;
    let mut app = App::new("en-US", fixed(Caps::DESKTOP, None));
    app.loaded = Some(loaded(large_model()));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 4);
    let idle = crate::panes::tree_work_done();
    steps(&mut h, 5);
    assert_eq!(crate::panes::tree_work_done(), idle, "frames without a keystroke");
    h.get_by_label("Search the fields").click();
    steps(&mut h, 2);
    let mut per_key = Vec::new();
    for c in "needle".chars() {
        let before = crate::panes::tree_work_done();
        h.event(Event::Text(c.to_string()));
        steps(&mut h, 3);
        per_key.push(crate::panes::tree_work_done() - before);
    }
    assert!(
        per_key.iter().all(|w| *w > 0 && *w < 2 * FIELDS),
        "one pass over the fields per keystroke: {per_key:?}"
    );
    assert_eq!(h.state().panes.search, "needle");
    // the match, two folders deep, is shown; the other fields are not
    assert!(h.query_by_label("Needle margin").is_some());
    assert!(h.query_by_label("Measure 123 06").is_none());
    // Enter takes the focus to it, as the Down arrow does
    h.key_press(Key::Enter);
    steps(&mut h, 3);
    assert!(h.get_by_label("Needle margin").is_focused(), "Enter");
    h.get_by_label("Search the fields").click();
    steps(&mut h, 2);
    h.key_press(Key::ArrowDown);
    steps(&mut h, 3);
    assert!(h.get_by_label("Needle margin").is_focused(), "Down arrow");
}

/// A search that keeps 5,000 fields draws those in view only, wherever the list is; the arrow keys go past the
/// last one in view, which comes into view, and the first match takes the focus from the bottom of the list.
#[test]
fn a_search_of_a_large_model_draws_the_rows_in_view() {
    let mut app = App::new("en-US", fixed(Caps::DESKTOP, None));
    app.loaded = Some(loaded(large_model()));
    app.panes.search = "col".into();
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 4);
    let per_frame = |h: &mut egui_kittest::Harness<'_, App>| {
        let before = crate::panes::rows_drawn();
        steps(h, 1);
        crate::panes::rows_drawn() - before
    };
    let top = per_frame(&mut h);
    assert!((10..200).contains(&top), "{top} rows drawn");
    assert!(h.query_by_label("Col 000 00").is_some() && h.query_by_label("Col 150 00").is_none());
    h.get_by_label("Col 000 00").focus();
    steps(&mut h, 2);
    for _ in 0..60 {
        h.key_press(egui::Key::ArrowDown);
        steps(&mut h, 1);
    }
    steps(&mut h, 4);
    assert!(
        h.query_by_label("Col 000 00").is_none(),
        "the list followed the keyboard"
    );
    assert!(h.query_by_label("Col 002 00").is_some());
    assert!(per_frame(&mut h) < 200);
    h.get_by_label("Search the fields").click();
    steps(&mut h, 2);
    h.key_press(egui::Key::Enter);
    steps(&mut h, 6);
    assert!(h.get_by_label("Col 000 00").is_focused());
}
