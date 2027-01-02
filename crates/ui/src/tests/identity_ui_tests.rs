//! Design › Visual identity (egui_kittest, over an engine session run in the test): a tile of the
//! gallery, by a click and from the keyboard, draws the report in its identity, the gallery says
//! which one it is in, one undo takes it back, and its other entries open their forms.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::format_ui_tests::{format_tab, open_card};
use super::harness;
use super::ribbon_tests::show_ribbon;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// A report with a histogram of ours.
fn session() -> Session {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "bicraftHistogram", "x": 40, "y": 40, "width": 400, "height": 300, "force": true}),
    );
    s
}

/// The same with rows to draw, its settings changed one by one from the plain look.
fn changed() -> Session {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let rows: Vec<Value> = (0..90)
        .map(|i| json!([i, 2 + (i * 37) % 11 + (i * 17) % 7]))
        .collect();
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Orders", "columns": [{"name": "Order", "type": "whole"}, {"name": "Days", "type": "whole"}], "rows": rows}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Orders", "name": "Count", "expression": "COUNTROWS(Orders)"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "bicraftHistogram", "x": 60, "y": 60, "width": 1100, "height": 580,
               "fields": [{"role": "values", "field": "Orders[Days]"}, {"role": "frequency", "field": "[Count]"}]}),
    )["visual"]
        .clone();
    for (object, property, value) in [
        ("idBars", "round", json!(100)),
        ("idFills", "kind", json!("dotted")),
        ("idFills", "color1", json!({"color": "#1545B8"})),
        ("idEdges", "color", json!({"color": "#111111"})),
        ("idEdges", "width", json!(3)),
        ("idAccent", "on", json!("largest")),
        ("idAccent", "color", json!({"color": "#F0442E"})),
    ] {
        run(
            &mut s,
            "visual.format",
            json!({"page": page, "visual": v, "objects": [{"object": object, "property": property, "value": value}]}),
        );
    }
    s
}

/// A ring of three energies, one of which no icon has a word of.
fn energies() -> Session {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Power"}));
    let columns = json!([{"name": "Source", "type": "text"}, {"name": "Share", "type": "whole"}]);
    let rows = json!([["Wind", 50], ["Solar", 30], ["Zorglub", 20]]);
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Energy", "columns": columns, "rows": rows}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Energy", "name": "Power", "expression": "SUM(Energy[Share])"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "bicraftRing", "x": 40, "y": 40, "width": 400, "height": 300,
               "fields": [{"role": "category", "field": "Energy[Source]"}, {"role": "value", "field": "[Power]"}]}),
    );
    s
}

fn open(lang: &str) -> Harness<'static, App> {
    open_on(lang, session)
}

fn open_on(lang: &str, make: fn() -> Session) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1500.0, 950.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() && h.state().placed.is_some() {
            break;
        }
    }
    show_ribbon(&mut h, RTab::Design);
    steps(&mut h, 2);
    h
}

/// The identity the report is drawn in, and the ground of its visual.
fn drawn(h: &Harness<'_, App>) -> (Value, Value) {
    let r = &h.state().loaded.as_ref().unwrap().snap["report"];
    (
        r["identity"]["current"].clone(),
        r["pages"][0]["visuals"][0]["identity"]["ground"]["color"].clone(),
    )
}

#[test]
fn a_tile_of_the_gallery_draws_the_report_in_its_identity() {
    let mut h = open("fr-FR");
    h.get_by_label("Identité visuelle").click();
    steps(&mut h, 3);
    let on = |h: &Harness<'_, App>, name: &str| {
        h.get_by_label(name).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    assert!(
        on(&h, "Sobre") && !on(&h, "Nuit"),
        "the plain look is the report's"
    );
    // from the keyboard, as by a click
    h.get_by_label("Nuit").focus();
    steps(&mut h, 2);
    h.key_press(Key::Enter);
    steps(&mut h, 6);
    assert_eq!(drawn(&h), (json!("Night"), json!("#141A2E")));
    h.get_by_label("Identité visuelle").click();
    steps(&mut h, 3);
    assert!(on(&h, "Nuit") && !on(&h, "Sobre"));
    h.get_by_label("Presse").click();
    steps(&mut h, 6);
    assert_eq!(drawn(&h).0, "Press");
    // one step back each
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    steps(&mut h, 5);
    assert_eq!(drawn(&h).0, "Night");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    steps(&mut h, 5);
    assert_eq!(drawn(&h), (Value::Null, Value::Null));
}

#[test]
fn the_gallerys_other_entries_open_their_forms() {
    let mut h = open("en-US");
    h.get_by_label("Visual identity").click();
    steps(&mut h, 3);
    h.get_by_label("Delete an identity…").click();
    steps(&mut h, 3);
    assert_eq!(h.state().form.as_ref().map(|f| f.id), Some("identity.delete"));
    assert!(!h.state().sent.iter().any(|c| c.id == "identity.delete"));
}

/// The first visual, selected, with its Format visual cards.
fn cards(h: &mut Harness<'_, App>, group: &str) {
    let page = h.state().page_names()[0].0.clone();
    let name = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0]["name"].clone();
    let sel = crate::ribbon::VisualSel {
        page,
        visual: name.as_str().unwrap().into(),
    };
    format_tab(h, &sel, group);
}

/// A setting of the drawing as `object.key` is drawn.
fn set(h: &Harness<'_, App>, section: &str, key: &str) -> Value {
    h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0]["identity"][section][key]
        .clone()
}

/// The settings are ordinary ones of the Format pane: the rounding by a slider, the value an
/// identity gives shown and changed alone, and kept as an identity from there.
#[test]
fn the_format_pane_shows_and_changes_each_setting() {
    let mut h = open("en-US");
    cards(&mut h, "Visual cards");
    assert!(h.query_by_label("Identity: bars").is_none());
    open_card(&mut h, "Bars");
    let slider = "Bars Rounding (%)";
    h.get_by_role_and_label(egui::Role::Slider, slider).focus();
    steps(&mut h, 2);
    h.key_press(Key::ArrowRight);
    steps(&mut h, 6);
    assert_eq!(set(&h, "bars", "round"), json!(1.0));
    // what says the same in the Style card is not shown twice
    h.get_by_role_and_label(egui::Role::Button, "Style")
        .scroll_to_me();
    steps(&mut h, 3);
    open_card(&mut h, "Style");
    assert!(h.query_by_label("Style Gradient").is_none());
    assert!(h.query_by_label("Style Animation").is_some());
    // an identity's own values show there, and one is changed alone
    crate::ribbon::invoke(h.state_mut(), "identity.apply", json!({"name": "Night"}));
    steps(&mut h, 6);
    let shown = h
        .get_by_role_and_label(egui::Role::Slider, slider)
        .accesskit_node()
        .numeric_value();
    assert_eq!(shown, Some(50.0));
    h.get_by_role_and_label(egui::Role::Slider, slider).focus();
    steps(&mut h, 2);
    h.key_press(Key::ArrowLeft);
    steps(&mut h, 6);
    assert_eq!(set(&h, "bars", "round"), json!(49.0));
    assert_eq!(set(&h, "fills", "kind"), "gradient");
    h.get_by_label("Save as an identity…").scroll_to_me();
    steps(&mut h, 3);
    h.get_by_label("Save as an identity…").click();
    steps(&mut h, 3);
    assert_eq!(h.state().form.as_ref().map(|f| f.id), Some("identity.save"));
}

/// `BICRAFT_FRAME_SHOTS=DIR` writes the pane beside a histogram whose settings were changed one by one.
#[test]
fn settings_changed_one_by_one_are_drawn() {
    let h = open_on("en-US", changed);
    assert_eq!(set(&h, "bars", "round"), json!(100.0));
    assert_eq!(set(&h, "fills", "kind"), "dotted");
    let Ok(dir) = bicraft_env::var("BICRAFT_FRAME_SHOTS") else {
        return;
    };
    shot(
        &dir,
        "identity-pane.png",
        changed,
        &["idBars", "idFills", "idEdges"],
    );
    shot(&dir, "motif-pane.png", motifs, &["idFills", "idGround"]);
}

/// The ring of energies with a motif for each and one on its ground.
fn motifs() -> Session {
    let mut s = energies();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let visual = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    let of = json!({"marks": ["zap"], "of": {"Wind": "wind", "Solar": "sun"}});
    let p = json!({"page": page, "visual": visual, "objects": [
        {"object": "idFills", "property": "kind", "value": "motif"},
        {"object": "idFills", "property": "motifs", "value": of},
        {"object": "idGround", "property": "motifs", "value": "zap"}]});
    s.execute("visual.format", &p).unwrap();
    s
}

/// Writes in `dir` the window with the Format pane's `cards` open beside the visual of the report `make` gives.
fn shot(dir: &str, file: &str, make: fn() -> Session, cards: &[&str]) {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("orders.pbip"));
    let mut o = crate::offscreen::Offscreen::new(egui::vec2(1500.0, 950.0), 2.0).unwrap();
    for _ in 0..60 {
        o.frame(&mut app);
    }
    let page = app.page_names()[0].0.clone();
    let name = app.loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0]["name"].clone();
    app.cmd.visual = Some(crate::ribbon::VisualSel {
        page,
        visual: name.as_str().unwrap().into(),
    });
    app.panes.format.tab = crate::format_pane::Tab::Format;
    for c in cards {
        app.panes.format.open.insert(format!("pack:{c}"));
    }
    let mut out = o.frame(&mut app);
    for _ in 0..40 {
        out = o.frame(&mut app);
    }
    let img = o.draw(&out).unwrap();
    let [w, high] = img.resolution();
    let rgba: Vec<u8> = img.pixels().iter().flat_map(egui::Color32::to_array).collect();
    let size = tiny_skia::IntSize::from_wh(w as u32, high as u32).unwrap();
    let png = tiny_skia::Pixmap::from_vec(rgba, size)
        .unwrap()
        .encode_png()
        .unwrap();
    std::fs::write(Path::new(dir).join(file), png).unwrap();
}

/// An image of one's own from the pane (docs/formats/visual-identity.md "An image of one's own"): its
/// settings show once the fill is an image, a button chooses the file, a sample shows how it is laid and
/// follows a setting, and the images of the report are listed for the next visual.
#[test]
fn an_image_is_chosen_in_the_pane_and_laid_as_it_is_set() {
    let mut h = open("en-US");
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg' width='40' height='30'><path d='M4 26 L36 4 L30 26 Z' fill='#117568'/></svg>";
    h.state_mut().shell.pick_image = Some(Box::new(move |_, slot| {
        *slot.borrow_mut() = Some(Some(Ok(("leaf.svg".to_string(), svg.to_vec()))));
    }));
    cards(&mut h, "Visual cards");
    open_card(&mut h, "Fill");
    let button = "Fill Image Choose a file…";
    assert!(h.query_by_label(button).is_none(), "no image is asked yet");
    let page = h.state().page_names()[0].0.clone();
    let name = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0]["name"].clone();
    let format = |h: &mut Harness<'_, App>, property: &str, value: Value| {
        let p = json!({"page": page, "visual": name, "objects": [{"object": "idFills", "property": property, "value": value}]});
        let c = crate::registry::find("visual.format").unwrap();
        crate::ribbon::send(h.state_mut(), c, p);
        steps(h, 6);
    };
    format(&mut h, "kind", json!("image"));
    h.get_by_label(button).scroll_to_me();
    steps(&mut h, 3);
    h.get_by_label(button).click();
    steps(&mut h, 8);
    assert_eq!(set(&h, "fills", "image1"), json!("leaf"), "{:?}", h.state().error);
    assert!(set(&h, "images", "leaf")["w"].is_number());
    assert!(h.query_by_label("Sample of leaf").is_some());
    assert_eq!(crate::pattern_ui::held(h.state()).len(), 1);
    let sample = |h: &Harness<'_, App>| crate::pattern_ui::shown(&h.ctx).unwrap();
    let before = sample(&h);
    format(&mut h, "imageRepeat", json!("bricks"));
    assert_ne!(sample(&h), before);
    // taken out from the list
    h.get_by_role_and_label(egui::Role::ComboBox, "Fill Image")
        .click();
    steps(&mut h, 3);
    h.get_by_role_and_label(egui::Role::Button, "None").click();
    steps(&mut h, 6);
    assert_eq!(set(&h, "fills", "image1"), Value::Null);
    assert_eq!(crate::pattern_ui::held(h.state()).len(), 1, "it stays at hand");
}

/// A small motif from the pane (docs/formats/visual-identity.md "A small motif on a colour"): its settings show
/// once the fill is one, an icon is chosen in the list, each value gets its own by its words, and the sample
/// follows a setting.
#[test]
fn a_motif_is_chosen_in_the_pane_by_colour_and_by_value() {
    let mut h = open_on("en-US", energies);
    cards(&mut h, "Visual cards");
    open_card(&mut h, "Fill");
    let button = "Fill Motifs Add a motif";
    assert!(h.query_by_label(button).is_none(), "no motif is asked yet");
    let page = h.state().page_names()[0].0.clone();
    let name = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"][0]["name"].clone();
    let format = |h: &mut Harness<'_, App>, property: &str, value: Value| {
        let p = json!({"page": page, "visual": name, "objects": [{"object": "idFills", "property": property, "value": value}]});
        let c = crate::registry::find("visual.format").unwrap();
        crate::ribbon::send(h.state_mut(), c, p);
        steps(h, 6);
    };
    let kept = |h: &Harness<'_, App>| -> Value {
        serde_json::from_str(set(h, "fills", "motifs").as_str().unwrap_or("null")).unwrap()
    };
    format(&mut h, "kind", json!("motif"));
    assert!(crate::motif_ui::shown(&h.ctx).is_none(), "nothing to show yet");
    h.get_by_label(button).scroll_to_me();
    steps(&mut h, 3);
    h.get_by_label(button).click();
    steps(&mut h, 4);
    let first = bicraft_lucide::search("")[0].name.clone();
    h.get_by_role_and_label(egui::Role::Button, &first).click();
    steps(&mut h, 8);
    assert_eq!(
        kept(&h)["marks"],
        json!([{"icon": first}]),
        "{:?}",
        h.state().error
    );
    assert!(kept(&h)["art"][&first].is_string());
    let before = crate::motif_ui::shown(&h.ctx).unwrap();
    format(&mut h, "motifSize", json!(24));
    assert_ne!(crate::motif_ui::shown(&h.ctx).unwrap(), before);
    let left = |name: &str| h.get_by_label(name).rect().left();
    assert!(
        left(&format!("Fill Motifs Motif 1: {first}")) < left(button),
        "the one for the next colour comes after"
    );
    h.get_by_label("One for each value").click();
    steps(&mut h, 8);
    let l = kept(&h);
    assert_eq!(
        l["of"]["Wind"]["icon"],
        bicraft_lucide::propose("Wind").unwrap().name,
        "{l}"
    );
    assert!(
        l["of"]["Zorglub"].is_null() && l["marks"][0]["icon"] == json!(first),
        "{l}"
    );
    // a value whose words propose nothing is given one alone
    h.get_by_label("For one value…").click();
    steps(&mut h, 4);
    h.get_by_label("Zorglub").click();
    steps(&mut h, 4);
    h.get_by_role_and_label(egui::Role::Button, &first).click();
    steps(&mut h, 8);
    let mut all = l["of"].clone();
    all["Zorglub"] = json!({"icon": first});
    assert_eq!(kept(&h)["of"], all, "the others keep theirs");
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    h.get_by_label("Not by value").click();
    steps(&mut h, 8);
    let l = kept(&h);
    assert!(l["of"].is_null() && l["marks"][0]["icon"] == json!(first), "{l}");
}
