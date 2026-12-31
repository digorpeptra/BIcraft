//! View as (Model › Security › View as) through the accessibility tree (egui_kittest, no GPU),
//! over an engine session run in the test: the dialog's None, Other user and role check boxes
//! and OK, the banner and its Stop viewing, in English and French, for a reader too. Every
//! gesture runs `view.interact {action: "view_as"}` and never touches the report.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;

/// Sales(Region, Manager, Amount) with roles East, West and Managers (Manager =
/// USERPRINCIPALNAME()), and a card of Total on the first page.
pub(super) fn rls_session() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Region", "Manager", "Amount"}, {{"East", "alice@contoso.test", 100}, {"West", "bob@contoso.test", 1000}, {"East", "alice@contoso.test", 5}})"#;
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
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
            json!({"table": "Sales", "name": "Manager", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])", "format_string": "#,0"}),
        ),
        ("role.add", json!({"name": "East"})),
        (
            "role.set_filter",
            json!({"role": "East", "table": "Sales", "filter_expression": "[Region] = \"East\""}),
        ),
        ("role.add", json!({"name": "West"})),
        (
            "role.set_filter",
            json!({"role": "West", "table": "Sales", "filter_expression": "[Region] = \"West\""}),
        ),
        ("role.add", json!({"name": "Managers"})),
        (
            "role.set_filter",
            json!({"role": "Managers", "table": "Sales", "filter_expression": "[Manager] = USERPRINCIPALNAME()"}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    let page = s
        .report
        .as_ref()
        .map(|r| r.pages[0].name.clone())
        .unwrap_or_default();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "card", "x": 40, "y": 40, "width": 300, "height": 160,
               "fields": [{"role": "Values", "field": "[Total]"}]}),
    );
    s.dirty = false;
    s.report_dirty = false;
    s
}

pub(super) fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, rls_session));
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1400.0, 860.0));
    steps(&mut h, 6);
    h
}

/// The snapshot's View as state.
fn view_as(h: &Harness<'_, App>) -> Value {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/interaction/view_as").cloned())
        .unwrap_or(Value::Null)
}

/// The card's value as the snapshot evaluates it.
fn total(h: &Harness<'_, App>) -> f64 {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| {
            l.snap
                .pointer("/report/pages/0/visuals/0/data/rows/0/0")
                .and_then(Value::as_f64)
        })
        .unwrap_or(f64::NAN)
}

/// Model tab, then View as: the dialog opens.
fn open_dialog(h: &mut Harness<'_, App>, tab: &str, button: &str) {
    // the tab, unless its ribbon is shown already (a click on the shown tab folds the ribbon)
    if h.query_by_label(button).is_none() {
        h.get_all_by_label(tab)
            .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Button)
            .unwrap_or_else(|| panic!("no {tab} tab"))
            .click();
        steps(h, 3);
    }
    // the ribbon scrolls sideways when its groups are wider than the window (View as is last)
    h.get_by_label(button).scroll_to_me();
    steps(h, 3);
    h.get_by_label(button).click();
    steps(h, 3);
    assert!(h.state().cmd.view_as.is_some(), "the dialog did not open");
}

#[test]
fn checking_a_role_and_ok_views_the_report_as_that_role() {
    let mut h = app("en-US");
    assert_eq!(total(&h), 1105.0);
    open_dialog(&mut h, "Modeling", "View as");
    for label in [
        "View as roles",
        "None",
        "Other user",
        "East",
        "West",
        "Managers",
        "OK",
        "Cancel",
    ] {
        h.get_by_label(label);
    }
    h.get_by_label("East").click();
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    assert!(h.state().cmd.view_as.is_none(), "OK closes the dialog");
    assert_eq!(
        h.state().last_action,
        Some(json!({"action": "view_as", "roles": ["East"], "user": null}))
    );
    assert_eq!(view_as(&h), json!({"roles": ["East"], "user": null}));
    assert_eq!(total(&h), 105.0);
    // the banner says who the report is seen as
    h.get_by_label("Now viewing as: East");
    h.get_by_label("Stop viewing");
    // view state: nothing unsaved
    let snap = h.state().loaded.as_ref().map(|l| l.snap.clone()).unwrap();
    assert_eq!(
        snap["dirty"],
        json!({"model": false, "report": false, "queries": false})
    );
}

#[test]
fn other_user_names_the_user_the_roles_see() {
    let mut h = app("en-US");
    open_dialog(&mut h, "Modeling", "View as");
    h.get_by_label("Other user").click();
    steps(&mut h, 2);
    h.get_by_label("User name or email").click();
    steps(&mut h, 1);
    h.get_by_label("User name or email").type_text("bob@contoso.test");
    steps(&mut h, 2);
    h.get_by_label("Managers").click();
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    assert_eq!(
        view_as(&h),
        json!({"roles": ["Managers"], "user": "bob@contoso.test"})
    );
    assert_eq!(total(&h), 1000.0);
    h.get_by_label("Now viewing as: Managers (bob@contoso.test)");
}

#[test]
fn stop_viewing_on_the_banner_shows_the_data_as_stored() {
    let mut h = app("en-US");
    open_dialog(&mut h, "Modeling", "View as");
    h.get_by_label("West").click();
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    assert_eq!(total(&h), 1000.0);
    h.get_by_label("Stop viewing").click();
    steps(&mut h, 6);
    assert_eq!(
        h.state().last_action,
        Some(json!({"action": "view_as", "roles": null}))
    );
    assert_eq!(view_as(&h), Value::Null);
    assert_eq!(total(&h), 1105.0);
    assert!(h.query_by_label("Stop viewing").is_none(), "the banner stays");
}

#[test]
fn none_clears_the_roles_and_cancel_changes_nothing() {
    let mut h = app("en-US");
    open_dialog(&mut h, "Modeling", "View as");
    h.get_by_label("East").click();
    steps(&mut h, 2);
    h.get_by_label("Cancel").click();
    steps(&mut h, 4);
    assert!(h.state().cmd.view_as.is_none());
    assert_eq!(view_as(&h), Value::Null);
    assert_eq!(h.state().last_action, None);
    // on again, then None and OK: stopped
    open_dialog(&mut h, "Modeling", "View as");
    h.get_by_label("East").click();
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    assert_eq!(total(&h), 105.0);
    open_dialog(&mut h, "Modeling", "View as");
    // the dialog opens on the current state
    assert_eq!(
        h.state().cmd.view_as.as_ref().map(|d| d.roles.clone()),
        Some(vec![
            ("East".into(), true),
            ("West".into(), false),
            ("Managers".into(), false)
        ])
    );
    h.get_by_label("None").click();
    steps(&mut h, 2);
    assert!(
        h.state()
            .cmd
            .view_as
            .as_ref()
            .is_some_and(|d| d.roles.iter().all(|(_, on)| !on))
    );
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    assert_eq!(view_as(&h), Value::Null);
    assert_eq!(total(&h), 1105.0);
}

#[test]
fn the_dialog_and_the_banner_in_french() {
    let mut h = app("fr-FR");
    open_dialog(&mut h, "Modélisation", "Afficher en tant que");
    for label in [
        "Afficher en tant que rôles",
        "Aucun",
        "Autre utilisateur",
        "Annuler",
    ] {
        h.get_by_label(label);
    }
    h.get_by_label("East").click();
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    h.get_by_label("Affichage en tant que : East");
    h.get_by_label("Arrêter l'affichage");
}

#[test]
fn a_reader_may_view_as_a_role() {
    let mut h = app("en-US");
    h.state_mut().access = Some("reader".into());
    steps(&mut h, 2);
    open_dialog(&mut h, "Modeling", "View as");
    h.get_by_label("East").click();
    steps(&mut h, 2);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    assert_eq!(total(&h), 105.0);
    // the role buttons that edit the model stay greyed for a reader
    let n = h.get_by_label("Manage roles");
    assert!(
        n.accesskit_node().is_disabled(),
        "Manage roles is enabled for a reader"
    );
}

/// A reader's snapshot under the server's model roles (`view.model_roles`, docs/server/auth.md "Model
/// roles"), or an editor's.
fn served(lang: &str, roles: Option<&[&str]>) -> Harness<'static, App> {
    let mut s = (*super::shop_snapshot().snap).clone();
    s["view"] = match roles {
        Some(r) => json!({"role": "reader", "session": "view", "model_roles": r}),
        None => json!({"role": "editor", "session": "edit"}),
    };
    let mut app = App::new(lang, super::fixed(Caps::DESKTOP, Some(super::loaded(s))));
    app.open_path(Path::new("roles.pbip"));
    let mut h = harness(app, (1400.0, 860.0));
    steps(&mut h, 6);
    h
}

/// The status bar's live region: its text.
fn live_text(h: &Harness<'_, App>) -> String {
    let n = h
        .root()
        .children_recursive()
        .find(|n| n.accesskit_node().role() == egui::accesskit::Role::Status)
        .expect("the status bar's live region");
    n.accesskit_node().label().unwrap_or_default()
}

#[test]
fn a_reader_under_the_servers_model_roles_sees_and_hears_the_banner() {
    let mut h = served("en-US", Some(&["East", "West"]));
    let text = "Model roles applied by the server: 2. The report shows only what they allow; they cannot be turned off.";
    // announced through the live region, then left alone (once)
    assert_eq!(live_text(&h), text);
    h.state_mut().status = "something else".into();
    steps(&mut h, 3);
    assert_eq!(live_text(&h), "something else", "announced again");
    // its name is its words; it takes the keyboard focus and nothing turns the roles off
    let n = h.get_by_label(text);
    n.focus();
    steps(&mut h, 2);
    assert!(
        h.get_by_label(text).accesskit_node().is_focused(),
        "not focusable"
    );
    assert!(h.query_by_label("Stop viewing").is_none());
    assert!(h.query_by_label_contains("Now viewing as").is_none());
    // in French
    let h = served("fr-FR", Some(&["East"]));
    let fr = "Rôles du modèle appliqués par le serveur : 1. Le rapport ne montre que ce qu'ils autorisent ; ils ne peuvent pas être désactivés.";
    assert_eq!(live_text(&h), fr);
    assert!(
        h.get_all_by_label(fr)
            .any(|n| n.accesskit_node().role() != egui::accesskit::Role::Status),
        "no French banner"
    );
    // roles that cannot be applied: why there is no page
    let mut h = served("en-US", Some(&["East"]));
    let l = h.state_mut().loaded.as_mut().unwrap();
    let mut snap = (*l.snap).clone();
    snap["view"]["roles_refused"] = json!("the model has no role `East`");
    l.snap = std::sync::Arc::new(snap);
    steps(&mut h, 3);
    assert!(live_text(&h).contains("nothing is shown"), "{}", live_text(&h));
    // an editor has none
    let h = served("en-US", None);
    assert!(h.query_by_label_contains("Model roles applied").is_none());
}

/// A frame of another site is often narrow: the band's words go on another line, whole.
#[test]
fn the_servers_banner_is_whole_in_a_narrow_window() {
    let mut h = served("en-US", Some(&["East"]));
    h.state_mut().chrome = crate::reading::Chrome::Report {
        tabs: true,
        fixed: true,
    };
    h.set_size(egui::vec2(420.0, 640.0));
    steps(&mut h, 4);
    let band = h
        .get_all_by_label_contains("cannot be turned off")
        .find(|n| n.accesskit_node().role() != egui::accesskit::Role::Status)
        .expect("the band")
        .rect();
    let window = h.ctx.content_rect();
    assert!(window.contains_rect(band), "{band:?} in {window:?}");
}
