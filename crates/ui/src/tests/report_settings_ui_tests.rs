//! File › Options and settings › Options (`options_dialog.rs`) and the Filters pane's eye
//! (`filters_pane.rs`) through the accessibility tree (egui_kittest, no GPU), over an engine
//! session: each check box, once OK is clicked, runs its command with the one value it changes and
//! the dialog shows the file's value back; the eye hides the Filters pane from readers, whose
//! window then has neither the pane nor its rail icon.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::backstage::Page;
use crate::shell::Caps;

fn session() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Region", "Amount"}, {{"North", 100}, {"South", 50}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Region", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    h
}

fn last(h: &Harness<'_, App>, id: &str) -> Value {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
        .unwrap_or(Value::Null)
}

fn setting(h: &Harness<'_, App>, key: &str) -> Value {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer(&format!("/report/settings/{key}")))
        .cloned()
        .unwrap_or(Value::Null)
}

/// Clicks the control labelled `label` in the Options dialog, scrolled into view first (a page
/// can be longer than the dialog).
pub(super) fn click_option(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    steps(h, 3);
    h.get_by_label(label).click();
}

/// File › Options and settings, then its Options entry: the dialog opens over the document, on
/// Current file › Data load.
pub(super) fn open_options(h: &mut Harness<'_, App>, file: &str, options: &str) {
    h.get_by_label(file).click();
    steps(h, 3);
    h.get_by_label(options).click();
    steps(h, 3);
    assert_eq!(h.state().backstage.as_ref().map(|b| b.page), Some(Page::Options));
    h.get_by_label("Options").click();
    steps(h, 3);
    assert!(h.state().backstage.is_none(), "the File view closes");
    assert_eq!(
        h.state().cmd.options.as_ref().map(|d| d.page),
        Some(crate::options_dialog::Page::FileDataLoad)
    );
}

/// Opens the dialog from the File view and chooses the page named `page` in its list.
pub(super) fn open_page(h: &mut Harness<'_, App>, file: &str, options: &str, page: &str) {
    open_options(h, file, options);
    click_option(h, page);
    steps(h, 3);
}

/// OK: the changes are applied.
pub(super) fn ok(h: &mut Harness<'_, App>) {
    h.get_by_label("OK").click();
    steps(h, 4);
    assert!(h.state().cmd.options.is_none(), "OK closes the dialog");
}

/// One option of a page: the dialog opened, the control clicked, OK.
fn apply(h: &mut Harness<'_, App>, page: &str, label: &str) {
    open_page(h, "File", "Options and settings", page);
    click_option(h, label);
    steps(h, 2);
    ok(h);
}

const REPORT: &str = "Report settings, current file";

#[test]
fn each_report_setting_runs_its_command_and_reads_back() {
    let mut h = app("en-US");
    for (label, param, value, read) in [
        (
            "Don't allow end users to save filters on this file in the Power BI service",
            "persistent_filters",
            json!(false),
            json!(false),
        ),
        (
            "Let report readers personalize the visuals",
            "personalize_visuals",
            json!(true),
            json!(true),
        ),
        (
            "Let visuals drill through to pages of other reports",
            "cross_report_drillthrough",
            json!(true),
            json!(true),
        ),
        (
            "Allow users to change filter types",
            "allow_change_filter_types",
            json!(false),
            json!(false),
        ),
        (
            "Show the Filters pane to report readers",
            "filter_pane_visible",
            json!(false),
            json!(false),
        ),
        (
            "Allow comments on this report in the Power BI service",
            "comments",
            json!(false),
            json!(false),
        ),
        (
            "Use the enhanced tooltips",
            "enhanced_tooltips",
            // a new report writes useEnhancedTooltips true
            json!(false),
            json!(false),
        ),
        (
            "Change default visual interaction from cross highlighting to cross filtering",
            "default_interaction",
            json!("filter"),
            json!("filter"),
        ),
    ] {
        apply(&mut h, REPORT, label);
        assert_eq!(last(&h, "report.settings"), json!({ param: value }), "{label}");
        assert_eq!(setting(&h, param), read, "{label}");
    }
    // a second click takes the value back
    apply(&mut h, REPORT, "Let report readers personalize the visuals");
    assert_eq!(setting(&h, "personalize_visuals"), json!(false));
    // Export data, a choice of three
    apply(&mut h, REPORT, "Don't allow exporting data");
    assert_eq!(last(&h, "report.settings"), json!({"export_data": "None"}));
}

#[test]
fn the_page_speaks_french() {
    let mut h = app("fr-FR");
    open_page(
        &mut h,
        "Fichier",
        "Options et paramètres",
        "Paramètres du rapport, fichier actuel",
    );
    for label in [
        "Paramètres du rapport, page du fichier actuel",
        "Filtres persistants",
        "Permettre aux lecteurs du rapport de personnaliser les visuels",
        "Permettre aux visuels d'extraire vers les pages d'autres rapports",
        "Autoriser les utilisateurs à changer les types de filtre",
        "Masquer l'en-tête des visuels aux lecteurs du rapport",
        "Afficher une zone de recherche dans le volet Filtres",
        "Service Power BI",
        "Mode développeur, pour tester les visuels personnalisés en cours d'écriture",
    ] {
        h.get_by_label(label);
    }
    click_option(
        &mut h,
        "Permettre aux lecteurs du rapport de personnaliser les visuels",
    );
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    steps(&mut h, 4);
    assert_eq!(setting(&h, "personalize_visuals"), json!(true));
}

#[test]
fn the_filters_pane_eye_hides_the_pane_from_readers() {
    let mut h = app("en-US");
    h.state_mut().prefs.panes.filters = true;
    steps(&mut h, 3);
    h.get_by_label("Hide the Filters pane from readers").click();
    steps(&mut h, 4);
    assert_eq!(last(&h, "report.settings"), json!({"filter_pane_visible": false}));
    assert_eq!(setting(&h, "filter_pane_visible"), json!(false));
    // the editor still has the pane, its eye now shows it again
    h.get_by_label("Collapse the Filters pane");
    h.get_by_label("Show the Filters pane to readers");
    // a reader has neither the pane nor its rail icon
    h.state_mut().access = Some("reader".into());
    steps(&mut h, 3);
    assert!(h.query_by_label("Collapse the Filters pane").is_none());
    assert!(h.query_by_label("Open the Filters pane").is_none());
    // shown again: the reader's pane is back
    h.state_mut().access = None;
    steps(&mut h, 3);
    h.get_by_label("Show the Filters pane to readers").click();
    steps(&mut h, 4);
    h.state_mut().access = Some("reader".into());
    steps(&mut h, 3);
    h.get_by_label("Collapse the Filters pane");
    assert!(h.query_by_label("Show the Filters pane to readers").is_none());
}

#[test]
fn regional_settings_set_the_model_culture_and_saving_is_on_its_page() {
    let mut h = app("en-US");
    open_page(
        &mut h,
        "File",
        "Options and settings",
        "Regional settings, current file",
    );
    let culture = |h: &Harness<'_, App>| {
        h.state()
            .loaded
            .as_ref()
            .and_then(|l| l.snap.pointer("/model/culture").cloned())
            .unwrap_or(Value::Null)
    };
    assert_ne!(culture(&h), json!("de-DE"));
    h.get_all_by_label("Model culture").last().unwrap().click();
    steps(&mut h, 3);
    h.get_by_label("de-DE").click();
    steps(&mut h, 3);
    assert_ne!(culture(&h), json!("de-DE"), "nothing runs before OK");
    ok(&mut h);
    assert_eq!(last(&h, "model.set"), json!({"culture": "de-DE"}));
    assert_eq!(
        culture(&h),
        json!("de-DE"),
        "the page reads the model's culture back"
    );
    // the report's default locale for format strings: Automatic until one is chosen
    open_page(
        &mut h,
        "File",
        "Options and settings",
        "Regional settings, current file",
    );
    h.get_all_by_label("Default locale for format strings")
        .last()
        .unwrap()
        .click();
    steps(&mut h, 3);
    h.get_by_label("fr-FR").click();
    steps(&mut h, 3);
    ok(&mut h);
    assert_eq!(last(&h, "report.settings"), json!({"locale": "fr-FR"}));
    assert_eq!(setting(&h, "locale"), json!("fr-FR"));
    // saving automatically is on Global › Save and recover
    open_page(&mut h, "File", "Options and settings", "Save and recover, global");
    h.get_all_by_label("Save automatically").next().unwrap();
}

#[test]
fn regional_settings_speak_french() {
    let mut h = app("fr-FR");
    open_page(
        &mut h,
        "Fichier",
        "Options et paramètres",
        "Paramètres régionaux, fichier actuel",
    );
    assert!(h.get_all_by_label("Culture du modèle").next().is_some());
    h.get_by_label("Annuler").click();
    steps(&mut h, 3);
    open_page(
        &mut h,
        "Fichier",
        "Options et paramètres",
        "Enregistrement et récupération, global",
    );
    assert!(h.get_all_by_label("Enregistrer automatiquement").next().is_some());
}

/// [`session`] with a column chart on its page.
fn session_with_chart() -> Session {
    let mut s = session();
    let page = s.snapshot()["report"]["pages"][0]["name"].clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "clusteredColumnChart", "x": 40, "y": 40,
                "width": 400, "height": 300,
                "fields": [{"role": "Category", "field": "Sales[Region]"},
                           {"role": "Y", "field": "Sales[Amount]"}]}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The window on [`session_with_chart`], its page drawn, the chart selected.
fn chart_app() -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session_with_chart)).with_sync_render();
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() && h.state().placed.is_some() {
            break;
        }
    }
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let page = snap["report"]["pages"][0]["name"].as_str().unwrap().to_string();
    let visual = snap["report"]["pages"][0]["visuals"][0]["name"]
        .as_str()
        .unwrap()
        .to_string();
    h.state_mut().cmd.visual = Some(crate::ribbon::VisualSel { page, visual });
    steps(&mut h, 4);
    h
}

#[test]
fn a_reader_has_no_visual_header_when_the_report_hides_it() {
    let mut h = chart_app();
    // the author's header, and a reader's while the report shows it
    h.get_by_label("More options");
    h.state_mut().access = Some("reader".into());
    steps(&mut h, 3);
    h.get_by_label("More options");
    h.state_mut().access = None;
    steps(&mut h, 2);
    apply(&mut h, REPORT, "Hide the visual header from report readers");
    assert_eq!(last(&h, "report.settings"), json!({"hide_visual_header": true}));
    assert_eq!(setting(&h, "hide_visual_header"), json!(true));
    // the author keeps it; a reader has none
    h.get_by_label("More options");
    h.state_mut().access = Some("reader".into());
    steps(&mut h, 3);
    assert!(h.query_by_label("More options").is_none());
    assert!(h.query_by_label("Focus mode").is_none());
}

#[test]
fn the_filters_pane_loses_its_search_box_when_the_report_turns_it_off() {
    let mut h = app("en-US");
    h.state_mut().prefs.panes.filters = true;
    steps(&mut h, 3);
    h.get_by_label("Search the filters");
    apply(&mut h, REPORT, "Show a search box in the Filters pane");
    assert_eq!(last(&h, "report.settings"), json!({"filter_pane_search": false}));
    assert_eq!(setting(&h, "filter_pane_search"), json!(false));
    h.get_by_label("Collapse the Filters pane");
    assert!(h.query_by_label("Search the filters").is_none());
    // a reader neither
    h.state_mut().access = Some("reader".into());
    steps(&mut h, 3);
    assert!(h.query_by_label("Search the filters").is_none());
}

#[test]
fn data_load_privacy_and_model_pages_run_their_commands() {
    let mut h = app("en-US");
    // type detection: a window preference Get data sends, saved by OK
    open_page(&mut h, "File", "Options and settings", "Data load, global");
    click_option(
        &mut h,
        "Detect column types and headers when reading files and web data",
    );
    steps(&mut h, 3);
    assert!(!h.state().prefs.no_type_detection, "nothing before OK");
    ok(&mut h);
    assert!(h.state().prefs.no_type_detection);
    // auto date/time: the model's annotation (a new model has it off)
    let model = |h: &Harness<'_, App>, key: &str| {
        h.state()
            .loaded
            .as_ref()
            .and_then(|l| l.snap.pointer(&format!("/model/{key}")).cloned())
            .unwrap_or(Value::Null)
    };
    const LOAD: &str = "Data load, current file";
    assert_eq!(model(&h, "auto_date_time"), json!(false));
    apply(&mut h, LOAD, "Auto date/time for this file");
    assert_eq!(last(&h, "model.set"), json!({"auto_date_time": true}));
    assert_eq!(model(&h, "auto_date_time"), json!(true));
    // the relationship options: the model's editor settings (not set in a new model)
    assert_eq!(model(&h, "autodetect_relationships"), Value::Null);
    apply(&mut h, LOAD, "Autodetect new relationships after data is loaded");
    assert_eq!(last(&h, "model.set"), json!({"autodetect_relationships": true}));
    assert_eq!(model(&h, "autodetect_relationships"), json!(true));
    // discourage implicit measures: model.set
    apply(
        &mut h,
        "Semantic model settings, current file",
        "Discourage implicit measures",
    );
    assert_eq!(
        last(&h, "model.set"),
        json!({"discourage_implicit_measures": true})
    );
    assert_eq!(model(&h, "discourage_implicit_measures"), json!(true));
    // several items of a calculation group: the default until it is set
    const MODEL: &str = "Semantic model settings, current file";
    assert_eq!(model(&h, "selection_expression_behavior"), Value::Null);
    apply(&mut h, MODEL, "A blank");
    assert_eq!(
        last(&h, "model.set"),
        json!({"selection_expression_behavior": "visual"})
    );
    assert_eq!(model(&h, "selection_expression_behavior"), "visual");
    apply(&mut h, MODEL, "The measure, as without the group");
    assert_eq!(
        last(&h, "model.set"),
        json!({"selection_expression_behavior": "automatic"})
    );
    // parallel loading of tables: model.set {parallel_loading}, 0 for the default
    assert_eq!(model(&h, "parallel_loading"), json!(0));
    apply(&mut h, LOAD, "One table at a time");
    assert_eq!(last(&h, "model.set"), json!({"parallel_loading": 1}));
    assert_eq!(model(&h, "parallel_loading"), json!(1));
    apply(&mut h, LOAD, "Custom");
    assert_eq!(last(&h, "model.set"), json!({"parallel_loading": 4}));
    open_page(&mut h, "File", "Options and settings", LOAD);
    assert!(h.query_by_label("Most tables loaded at once").is_some());
    // the options BIcraft does not apply are notes with the reason, never check boxes, under one
    // line
    h.get_by_label_contains("BIcraft does not apply").click();
    steps(&mut h, 8);
    h.get_by_label("Background data");
    assert!(
        h.get_all_by_label_contains("Not applied by BIcraft:")
            .next()
            .is_some()
    );
    h.get_by_label("Cancel").click();
    steps(&mut h, 3);
    // privacy: the Data source settings dialog
    open_page(&mut h, "File", "Options and settings", "Privacy, current file");
    click_option(&mut h, "Data source settings");
    steps(&mut h, 4);
    assert!(h.state().backstage.is_none());
    assert!(h.state().cmd.source_settings.is_some());
    h.state_mut().cmd.source_settings = None;
    h.state_mut().cmd.options = None;
    steps(&mut h, 2);
    // Get data sends the preference
    crate::get_data::open(h.state_mut());
    if let Some(d) = h.state_mut().cmd.get_data.as_mut() {
        d.path = "sales.csv".into();
    }
    crate::get_data::connect(h.state_mut());
    steps(&mut h, 3);
    assert_eq!(last(&h, "source.navigate")["detect_types"], json!(false));
}

#[test]
fn the_new_pages_speak_french() {
    let mut h = app("fr-FR");
    open_options(&mut h, "Fichier", "Options et paramètres");
    for label in [
        "GLOBAL",
        "FICHIER ACTUEL",
        "Chargement des données, global",
        "Chargement des données, fichier actuel",
        "Confidentialité, fichier actuel",
        "Paramètres du modèle sémantique, fichier actuel",
        "Paramètres du rapport, fichier actuel",
        "Rechercher un paramètre",
        "Annuler",
    ] {
        assert!(h.get_all_by_label(label).next().is_some(), "{label}");
    }
    h.get_by_label("Chargement des données, fichier actuel").click();
    steps(&mut h, 3);
    for label in [
        "Chargement parallèle des tables",
        "Une table à la fois",
        "Date/heure automatique pour ce fichier",
    ] {
        assert!(h.get_all_by_label(label).next().is_some(), "{label}");
    }
    h.get_by_label("Confidentialité, fichier actuel").click();
    steps(&mut h, 3);
    assert!(
        h.get_all_by_label("Paramètres de source de données")
            .next()
            .is_some()
    );
}
