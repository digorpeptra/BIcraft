//! The Value styles dialog through the accessibility tree (egui_kittest, no GPU, G152): the Model
//! tab's Value styles opens it on the selected column, its rules come from the engine, Add rule
//! gives a typed condition editor, the preview shows each value's colour, OK sends one
//! `column.set_value_styles` with "Apply to report" and "Apply automatically", the result said
//! in the status bar; the French labels.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// Sales(City, Amount), with a rule on City.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Amount,City\n1.5,Lille\n2,Nice\n3,Paris\n"}),
        ),
        ("report.new", json!({})),
        (
            "column.set_value_styles",
            json!({"table": "Sales", "column": "City", "styles": {"rules": [
                {"when": {"equals": "Lille"}, "style": {"color": "#AA0000"}}
            ]}}),
        ),
    ] {
        s.execute(id, &p).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let shell = engine_shell(Caps::DESKTOP, session);
    let mut app = App::new(lang, shell).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (2200.0, 1000.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

fn open(h: &mut Harness<'_, App>) {
    crate::value_styles_dialog::open(h.state_mut(), "Sales", "City");
    steps(h, 8);
}

fn last_sent(h: &Harness<'_, App>, id: &str) -> Option<Value> {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
}

#[test]
fn the_ribbon_opens_the_dialog_on_the_selected_column() {
    let mut h = app("en-US");
    h.state_mut().ribbon_tab = RTab::Model;
    steps(&mut h, 2);
    // no column selected: said, nothing sent
    h.get_by_label("Value styles").click();
    steps(&mut h, 4);
    assert!(h.state().cmd.value_styles.is_none());
    assert!(
        h.state()
            .error
            .as_deref()
            .is_some_and(|e| e.contains("Select a column first"))
    );
    // the palette's form names the column: the dialog opens on it
    crate::ribbon::invoke(
        h.state_mut(),
        "column.set_value_styles",
        json!({"table": "Sales", "column": "City"}),
    );
    steps(&mut h, 8);
    let d = h.state().cmd.value_styles.clone().expect("the dialog is open");
    assert_eq!(d.column, "City");
    assert!(
        last_sent(&h, "column.set_value_styles").is_none(),
        "nothing saved yet"
    );
}

#[test]
fn rules_are_edited_previewed_and_saved_in_one_command() {
    let mut h = app("en-US");
    open(&mut h);
    let d = h.state().cmd.value_styles.clone().expect("the dialog is open");
    assert!(d.loaded);
    assert_eq!(d.kind, "text");
    assert_eq!(d.rows.len(), 1, "the saved rule is listed");
    h.get_by_label("Rule 1: condition");
    h.get_by_label("Rule 1: values, one per line");
    h.get_by_label("Rule 1: Chart colour");
    // the preview lists each value with the rule that styles it
    h.get_by_label("Lille");
    h.get_by_label("Paris");
    // a second rule: starts with, its colour, then OK
    h.get_by_label("Add rule").click();
    steps(&mut h, 4);
    h.get_by_label("Rule 2: condition");
    {
        let d = h.state_mut().cmd.value_styles.as_mut().unwrap();
        let r = d.rows.get_mut(1).unwrap();
        r.op = crate::value_styles_dialog::Op::StartsWith;
        r.text = "pa".into();
        r.ignore_case = true;
        r.background = "#00AA00".into();
    }
    steps(&mut h, 8);
    // the preview follows the rules being edited
    let p = last_sent(&h, "column.value_styles").unwrap();
    assert_eq!(
        p["styles"]["rules"][1]["when"],
        json!({"starts_with": "pa", "ignore_case": true})
    );
    h.get_by_label("Ignore case (rule 2)");
    h.get_by_label("Apply to report");
    h.get_by_label("Apply automatically");
    h.get_by_label("OK").click();
    steps(&mut h, 8);
    let p = last_sent(&h, "column.set_value_styles").expect("OK sent the styles");
    assert_eq!(p["table"], "Sales");
    assert_eq!(p["apply"], true);
    assert_eq!(p["styles"]["auto"], true);
    assert_eq!(p["styles"]["rules"].as_array().map(Vec::len), Some(2));
    assert_eq!(p["styles"]["rules"][1]["style"], json!({"background": "#00AA00"}));
    assert!(h.state().cmd.value_styles.is_none(), "closed when saved");
    assert!(
        h.state().status.contains("Value styles saved"),
        "{}",
        h.state().status
    );
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
}

#[test]
fn a_rule_without_a_colour_is_refused_in_the_dialog() {
    let mut h = app("en-US");
    open(&mut h);
    h.get_by_label("Add rule").click();
    steps(&mut h, 4);
    {
        let d = h.state_mut().cmd.value_styles.as_mut().unwrap();
        d.rows.get_mut(1).unwrap().text = "Nice".into();
    }
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    steps(&mut h, 4);
    assert!(last_sent(&h, "column.set_value_styles").is_none());
    h.get_by_label_contains("Rule 2: pick a colour.");
}

#[test]
fn an_icon_is_picked_from_the_matching_names_and_saved_with_its_colour() {
    let mut h = app("en-US");
    open(&mut h);
    h.get_by_label("Rule 1: icon");
    {
        let d = h.state_mut().cmd.value_styles.as_mut().unwrap();
        d.rows.get_mut(0).unwrap().icon = "circle-ch".into();
    }
    steps(&mut h, 4);
    // the icons whose words start with what is typed are offered; one click picks it
    h.get_by_label("Rule 1: icon: circle-check").click();
    steps(&mut h, 4);
    {
        let d = h.state_mut().cmd.value_styles.as_mut().unwrap();
        let r = d.rows.first().unwrap();
        assert_eq!(r.icon, "circle-check");
        d.rows.get_mut(0).unwrap().icon_color = "#00AA00".into();
    }
    steps(&mut h, 4);
    h.get_by_label("Rule 1: Icon colour");
    h.get_by_label("OK").click();
    steps(&mut h, 8);
    let p = last_sent(&h, "column.set_value_styles").expect("OK sent the styles");
    assert_eq!(
        p["styles"]["rules"][0]["style"]["icon"],
        json!({"name": "circle-check", "color": "#00AA00"})
    );
    assert_eq!(p["styles"]["rules"][0]["style"]["color"], "#AA0000");
}

#[test]
fn an_image_file_becomes_a_data_url_and_is_saved_with_the_rule() {
    // a 1 x 1 PNG
    const PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0,
        0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89,
    ];
    let mut h = app("en-US");
    h.state_mut().shell.pick_image = Some(Box::new(|_, slot| {
        *slot.borrow_mut() = Some(Some(Ok(("dot.png".into(), PNG.to_vec()))));
    }));
    open(&mut h);
    h.get_by_label("Rule 1: image URL");
    h.get_by_label("Rule 1: choose an image file").click();
    steps(&mut h, 4);
    let url = h.state().cmd.value_styles.as_ref().unwrap().rows[0].image.clone();
    assert!(url.starts_with("data:image/png;base64,iVBORw0KGgo"), "{url}");
    h.get_by_label("OK").click();
    steps(&mut h, 8);
    let p = last_sent(&h, "column.set_value_styles").expect("OK sent the styles");
    assert_eq!(p["styles"]["rules"][0]["style"]["image"], json!(url));
    // an SVG file is written as utf8 text with # and quotes percent-encoded; others are refused
    let l = crate::i18n::Lang::En;
    let svg = crate::value_styles_dialog::image_url(
        b"<svg xmlns=\"http://www.w3.org/2000/svg\">\n<rect fill=\"#AA0000\"/></svg>",
        l,
    )
    .unwrap();
    assert!(svg.starts_with("data:image/svg+xml;utf8,<svg"), "{svg}");
    assert!(
        !svg.contains('"') && !svg.contains('#') && !svg.contains('\n'),
        "{svg}"
    );
    assert!(crate::value_styles_dialog::image_url(b"GIF89a", l).is_err());
}

#[test]
fn the_dialog_speaks_french() {
    let mut h = app("fr-FR");
    open(&mut h);
    h.get_by_label("Règle 1 : condition");
    h.get_by_label("Ajouter une règle");
    h.get_by_label("Appliquer au rapport");
    h.get_by_label("Appliquer automatiquement");
    h.get_by_label("Supprimer les styles");
    h.get_by_label("Aperçu");
    h.get_by_label("Règle 1 : icône");
    h.get_by_label_contains("Les règles s'appliquent dans l'ordre");
}
