//! The Model explorer's objects in the Properties pane (G61) through the accessibility tree
//! (egui_kittest, no GPU): a calculation item, a role, a shared expression, a culture and a
//! hierarchy are selected in the tree and edited by their engine commands; the search box; a
//! layout tab's Add related tables and Remove from layout; a long tree lays out the rows in view.

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::model_sec_ui_tests::{app_with, last_sent, session};
use crate::App;
use crate::model_explorer::Tab;
use crate::model_view::{Item, Sel};

/// The shop of [`session`] with a calculation group Time (Current, YTD), the role Readers, the
/// culture fr-FR, the parameter Base, the hierarchy Product › Products and the relationship
/// Sales → Product.
fn rich() -> Session {
    let mut s = session();
    for (id, p) in [
        ("calculation_group.add", json!({"name": "Time"})),
        (
            "calculation_item.add",
            json!({"group": "Time", "name": "Current", "expression": "SELECTEDMEASURE()"}),
        ),
        (
            "calculation_item.add",
            json!({"group": "Time", "name": "YTD", "expression": "SELECTEDMEASURE()"}),
        ),
        ("role.add", json!({"name": "Readers"})),
        ("culture.add", json!({"name": "fr-FR"})),
        (
            "expression.add",
            json!({"name": "Base", "expression": "\"x\" meta [IsParameterQuery = true, Type = \"Text\", IsParameterQueryRequired = true]"}),
        ),
        (
            "hierarchy.add",
            json!({"table": "Product", "name": "Products", "levels": ["Name", "ProductKey"]}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[ProductKey]", "to": "Product[ProductKey]"}),
        ),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s
}

fn model_view(lang: &str) -> Harness<'static, App> {
    let mut h = app_with(lang, rich);
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 4);
    h
}

/// A left click on the explorer's row labelled `label`: the right-most widget of that label
/// (the explorer is the right-most pane; the diagram and the Properties pane may share it).
fn row(h: &mut Harness<'static, App>, label: &str) {
    let at = h
        .get_all_by_label(label)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .unwrap_or_else(|| panic!("no row `{label}`"));
    super::canvas_ui_tests::click_with(h, at.center(), egui::Modifiers::NONE);
    steps(h, 4);
}

/// A right click on the explorer's row `label`, then its menu item `item` (the lowest widget of
/// that label).
fn menu(h: &mut Harness<'static, App>, label: &str, item: &str) {
    let at = h
        .get_all_by_label(label)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .unwrap_or_else(|| panic!("no row `{label}`"));
    super::backstage_tests::right_click(h, at.center());
    let at = h
        .get_all_by_label(item)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap_or_else(|| panic!("no menu item `{item}`"));
    super::canvas_ui_tests::click_with(h, at.center(), egui::Modifiers::NONE);
    steps(h, 6);
}

fn model_tab(h: &mut Harness<'static, App>) {
    h.state_mut().model_view.explorer.tab = Tab::Model;
    steps(h, 3);
}

/// Types `text` into the Properties pane's text field `label` (its text replaced), then Enter.
fn type_field(h: &mut Harness<'static, App>, label: &str, text: &str) {
    h.get_by_role_and_label(Role::TextInput, label).click();
    steps(h, 2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.key_press(egui::Key::Backspace);
    h.get_by_role_and_label(Role::TextInput, label).type_text(text);
    steps(h, 2);
    h.key_press(egui::Key::Enter);
    steps(h, 4);
}

/// Picks `option` in the Properties pane's list `list`.
fn pick(h: &mut Harness<'static, App>, list: &str, option: &str) {
    let r = h.get_by_role_and_label(Role::ComboBox, list).rect();
    super::canvas_ui_tests::click_with(h, r.center(), egui::Modifiers::NONE);
    steps(h, 2);
    let r = h
        .get_all_by_label(option)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap_or_else(|| panic!("no option `{option}`"));
    super::canvas_ui_tests::click_with(h, r.center(), egui::Modifiers::NONE);
    steps(h, 4);
}

fn snap(h: &Harness<'_, App>, pointer: &str) -> Value {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer(pointer).cloned())
        .unwrap_or(Value::Null)
}

#[test]
fn a_calculation_item_is_selected_and_edited_in_the_properties_pane() {
    let mut h = model_view("en-US");
    model_tab(&mut h);
    row(&mut h, "Calculation groups (1)");
    row(&mut h, "Time");
    row(&mut h, "YTD");
    assert_eq!(
        h.state().model_view.sel,
        Some(Sel::Item(Item::CalcItem {
            group: "Time".into(),
            name: "YTD".into()
        }))
    );
    // its pane, not its form
    assert!(h.state().form.is_none(), "no form opens");
    h.get_by_label("Format string expression");
    type_field(&mut h, "Description", "Year to date");
    assert_eq!(
        last_sent(&h, "calculation_item.set"),
        Some(json!({"group": "Time", "name": "YTD", "description": "Year to date"}))
    );
    let items = snap(&h, "/model/tables");
    let time = items
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "Time")
        .unwrap();
    assert_eq!(time["calculation_item_details"][1]["description"], "Year to date");
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
}

#[test]
fn a_role_takes_its_permission_and_description_in_the_properties_pane() {
    let mut h = model_view("en-US");
    model_tab(&mut h);
    row(&mut h, "Roles (1)");
    row(&mut h, "Readers");
    assert_eq!(
        h.state().model_view.sel,
        Some(Sel::Item(Item::Role("Readers".into())))
    );
    pick(&mut h, "Model permission", "readRefresh");
    assert_eq!(
        last_sent(&h, "role.set"),
        Some(json!({"name": "Readers", "model_permission": "readRefresh"}))
    );
    type_field(&mut h, "Description", "Read only");
    assert_eq!(
        last_sent(&h, "role.set"),
        Some(json!({"name": "Readers", "description": "Read only"}))
    );
    let r = snap(&h, "/model/security/0");
    assert_eq!(r["model_permission"], "readRefresh");
    assert_eq!(r["description"], "Read only");
}

#[test]
fn a_shared_expression_and_a_culture_show_their_properties_in_french() {
    let mut h = model_view("fr-FR");
    model_tab(&mut h);
    row(&mut h, "Expressions partagées (1)");
    row(&mut h, "Base");
    assert_eq!(
        h.state().model_view.sel,
        Some(Sel::Item(Item::Expression("Base".into())))
    );
    h.get_by_label("Paramètre");
    type_field(&mut h, "Groupe de requêtes", "Paramètres");
    assert_eq!(
        last_sent(&h, "expression.set"),
        Some(json!({"name": "Base", "query_group": "Paramètres"}))
    );
    assert_eq!(snap(&h, "/model/expression_details/0/query_group"), "Paramètres");
    row(&mut h, "Cultures (1)");
    row(&mut h, "fr-FR");
    assert_eq!(
        h.state().model_view.sel,
        Some(Sel::Item(Item::Culture("fr-FR".into())))
    );
    h.get_by_label("Schéma linguistique");
    // the data sources' branch is there, empty
    h.get_by_label("Sources de données (0)");
}

#[test]
fn a_hierarchy_is_listed_under_its_table_and_hidden_from_the_pane() {
    let mut h = model_view("en-US");
    row(&mut h, "Product");
    row(&mut h, "Products");
    assert_eq!(
        h.state().model_view.sel,
        Some(Sel::Item(Item::Hierarchy {
            table: "Product".into(),
            name: "Products".into()
        }))
    );
    // its levels under it: ProductKey as a column of Product and as a level of Products
    assert_eq!(h.query_all_by_label("ProductKey").count(), 2);
    h.get_by_label("Name › ProductKey");
    h.get_by_label("Is hidden").click();
    steps(&mut h, 4);
    assert_eq!(
        last_sent(&h, "hierarchy.set"),
        Some(json!({"table": "Product", "name": "Products", "hidden": true}))
    );
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
}

#[test]
fn the_search_box_keeps_the_matching_rows() {
    let mut h = model_view("en-US");
    let rows = |h: &Harness<'_, App>| -> Vec<Sel> { h.state().model_view.explorer.order.clone() };
    assert!(rows(&h).contains(&Sel::Table("Product".into())));
    h.get_by_label("Search the model").click();
    steps(&mut h, 2);
    h.get_by_label("Search the model").type_text("reg");
    steps(&mut h, 4);
    // Region by its name; Sales by its column Region, alone; Product and Time not at all
    assert_eq!(
        rows(&h),
        vec![
            Sel::Table("Sales".into()),
            Sel::Column {
                table: "Sales".into(),
                name: "Region".into()
            },
            Sel::Table("Region".into()),
            Sel::Column {
                table: "Region".into(),
                name: "Region".into()
            },
        ]
    );
}

#[test]
fn a_layout_tab_adds_related_tables_and_removes_one() {
    let mut h = model_view("en-US");
    crate::ribbon::invoke(
        h.state_mut(),
        "diagram.add",
        json!({"name": "Orders", "tables": ["Sales"]}),
    );
    steps(&mut h, 6);
    h.state_mut().model_view.layout = Some("Orders".into());
    steps(&mut h, 4);
    menu(&mut h, "Sales", "Add related tables");
    let p = last_sent(&h, "diagram.move").expect("Add related tables");
    assert_eq!(p["diagram"], "Orders");
    assert_eq!(p["tables"][0]["table"], "Product");
    let tables = |h: &Harness<'_, App>| -> Vec<String> {
        snap(h, "/model/diagram/layouts/1/nodes")
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|n| n["table"].as_str().map(str::to_string))
            .collect()
    };
    assert_eq!(tables(&h), ["Sales", "Product"]);
    menu(&mut h, "Product", "Remove from layout");
    assert_eq!(
        last_sent(&h, "diagram.remove_tables"),
        Some(json!({"tables": ["Product"], "diagram": "Orders"}))
    );
    assert_eq!(tables(&h), ["Sales"]);
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
}

/// A thin report's session: a report, no model, a package whose `Connections` part names a live
/// connection to a model published in the Power BI service.
fn thin() -> Session {
    let mut s = super::backstage_tests::report_session(1);
    s.model = None;
    let mut package = bicraft_opc::Package::default();
    let conn = r#"{"Version":4,"Connections":[{"Name":"EntityDataSource","ConnectionString":"Data Source=powerbi://api.powerbi.com/v1.0/myorg/Finance;Initial Catalog=Sales Model","ConnectionType":"pbiServiceXmlaStyleLive"}]}"#;
    package.put("Connections", conn.as_bytes().to_vec(), true);
    s.source = Some(bicraft_engine::Source::Package {
        path: "Thin.pbix".into(),
        package,
    });
    s
}

/// The Model view of a thin report says where its model is and that BIcraft does not open it, a
/// known limitation not pursued by the maintainers' decision (docs/gaps.md G12), in English and
/// in French.
#[test]
fn a_thin_report_says_its_model_is_published() {
    let h = app_with("en-US", thin);
    h.get_by_label_contains("published in the Power BI service");
    h.get_by_label_contains("powerbi://api.powerbi.com/v1.0/myorg/Finance");
    h.get_by_label_contains("Sales Model");
    h.get_by_label_contains("the model is not opened");
    let h = app_with("fr-FR", thin);
    h.get_by_label_contains("publié dans le service Power BI");
    h.get_by_label_contains("Sales Model");
}

/// G127: a table's menu holds BIcraft's own partition commands (Desktop shows no partitions):
/// New partition and Delete partition open their forms on the table and run, Edit partition
/// opens its form on the table; none is a ribbon button any more.
#[test]
fn a_tables_menu_adds_edits_and_deletes_a_partition() {
    let mut h = model_view("en-US");
    let partitions = |h: &Harness<'_, App>| -> Vec<String> {
        snap(h, "/model/tables")
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .find(|t| t["name"] == "Sales")
            .and_then(|t| t["partitions"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|p| p.as_str().map(str::to_string))
            .collect()
    };
    assert_eq!(partitions(&h).len(), 1);
    let fill = |h: &mut Harness<'static, App>, id: &str, name: &str, text: &str| {
        let f = h.state_mut().form.as_mut().expect("the command's form");
        assert_eq!(f.id, id);
        let table = f.inputs.iter().find(|i| i.field.name == "table").unwrap();
        assert_eq!(table.text, "Sales", "the form opens on the table clicked");
        if let Some(i) = f.inputs.iter_mut().find(|i| i.field.name == name) {
            i.text = text.to_string();
        }
        crate::form::run(h.state_mut());
        steps(h, 8);
    };
    menu(&mut h, "Sales", "New partition");
    fill(
        &mut h,
        "partition.add",
        "expression",
        "#table(type table [ProductKey = number, Region = text, Amount = number], {{3, \"N\", 1}})",
    );
    assert_eq!(last_sent(&h, "partition.add").unwrap()["table"], "Sales");
    let two = partitions(&h);
    assert_eq!(two.len(), 2, "{:?}", h.state().form.as_ref().map(|f| &f.result));
    h.state_mut().form = None;
    steps(&mut h, 2);
    menu(&mut h, "Sales", "Edit partition");
    assert_eq!(h.state().form.as_ref().map(|f| f.id), Some("partition.set"));
    h.state_mut().form = None;
    steps(&mut h, 2);
    menu(&mut h, "Sales", "Delete partition");
    let added = two.last().cloned().unwrap();
    fill(&mut h, "partition.remove", "name", &added);
    assert_eq!(last_sent(&h, "partition.remove").unwrap()["name"], json!(added));
    assert_eq!(partitions(&h).len(), 1);
    let ribbon = crate::ribbon::ribbon_ids();
    for id in ["partition.add", "partition.set", "partition.remove"] {
        assert!(!ribbon.contains(&id), "{id} is a ribbon button");
    }
}

fn with_measure() -> Session {
    let mut s = rich();
    s.execute(
        "measure.add",
        &json!({"table": "Sales", "name": "Pic", "expression": "\"data:image/png;base64,\""}),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    s.dirty = false;
    s
}

/// A measure's Data category list in the Properties pane sends `measure.set {data_category}`,
/// and the snapshot then shows it (Image URL, further down the list, draws the measure's text as
/// an image).
#[test]
fn a_measure_takes_its_data_category_in_the_properties_pane() {
    let mut h = app_with("en-US", with_measure);
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 4);
    row(&mut h, "Sales");
    row(&mut h, "Pic");
    // the list's first entries are in view (the Image URL entry is below them, in its scroll)
    pick(&mut h, "Data category", "City");
    assert_eq!(
        last_sent(&h, "measure.set"),
        Some(json!({"table": "Sales", "name": "Pic", "data_category": "City"}))
    );
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
    let measures = snap(&h, "/model/tables");
    assert!(
        measures.to_string().contains("\"data_category\":\"City\""),
        "{measures}"
    );
}

/// Shift+F10 on the model diagram with `sel` selected: the diagram's menu for it.
fn diagram_menu(h: &mut Harness<'static, App>, sel: Sel) {
    h.state_mut().model_view.select(Some(sel));
    steps(h, 2);
    h.get_by_label("Model diagram").focus();
    steps(h, 2);
    for pressed in [true, false] {
        h.event_modifiers(
            egui::Event::Key {
                key: egui::Key::F10,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: egui::Modifiers::SHIFT,
            },
            egui::Modifiers::SHIFT,
        );
        h.step();
    }
    steps(h, 3);
}

/// The lowest widget labelled `label` (the open menu's item) clicked.
fn click_lowest(h: &mut Harness<'static, App>, label: &str) {
    let at = h
        .get_all_by_label(label)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap_or_else(|| panic!("no menu item `{label}`"));
    super::canvas_ui_tests::click_with(h, at.center(), egui::Modifiers::NONE);
    steps(h, 6);
}

/// The diagram's menu on a table has Mark as date table (its dialog) and on
/// a relationship Properties (the Edit relationship window); the explorer's table and column rows
/// have Hide (`table.set` / `column.set {hidden}`, at once).
#[test]
fn the_diagrams_and_the_explorers_menus_mark_open_and_hide() {
    let mut h = model_view("en-US");
    diagram_menu(&mut h, Sel::Table("Sales".into()));
    click_lowest(&mut h, "Mark as date table");
    let d = h
        .state()
        .cmd
        .mark_date
        .as_ref()
        .expect("Mark as date table's dialog");
    assert_eq!(d.table, "Sales");
    h.state_mut().cmd.mark_date = None;
    steps(&mut h, 2);
    diagram_menu(&mut h, Sel::Rel(0));
    click_lowest(&mut h, "Properties");
    assert!(
        h.state().cmd.rel_edit.as_ref().is_some_and(|e| e.old.is_some()),
        "the Edit relationship window on the line"
    );
    h.state_mut().cmd.rel_edit = None;
    steps(&mut h, 2);
    menu(&mut h, "Product", "Hide");
    assert_eq!(
        last_sent(&h, "table.set"),
        Some(json!({"name": "Product", "hidden": true}))
    );
    assert_eq!(snap(&h, "/model/tables/1/hidden"), json!(true));
}

/// `rich` with Sales[Region] and the measure Total hidden.
fn with_hidden() -> Session {
    let mut s = rich();
    for (id, p) in [
        (
            "column.set",
            json!({"table": "Sales", "name": "Region", "hidden": true}),
        ),
        (
            "measure.set",
            json!({"table": "Sales", "name": "Total", "hidden": true}),
        ),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s
}

/// Unhide all and Properties in the Model view (G166): the diagram's table menu unhides its
/// hidden column and measure in one `model.set_properties` (one undo step, G190), and the
/// explorer's table menu has it too; Properties selects the object alone, its Properties pane on
/// it.
#[test]
fn the_model_views_menus_unhide_all_and_show_the_properties() {
    let mut h = app_with("en-US", with_hidden);
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 4);
    let shown = |h: &Harness<'_, App>| {
        let t = snap(h, "/model/tables/0");
        ["columns", "measures"].iter().all(|k| {
            t[*k]
                .as_array()
                .is_some_and(|a| a.iter().all(|o| o["hidden"] != json!(true)))
        })
    };
    assert!(!shown(&h));
    diagram_menu(&mut h, Sel::Table("Sales".into()));
    click_lowest(&mut h, "Unhide all");
    for _ in 0..200 {
        if shown(&h) {
            break;
        }
        h.step();
    }
    assert!(shown(&h), "Region and Total are shown");
    assert_eq!(
        last_sent(&h, "model.set_properties"),
        Some(json!({
            "objects": [{"table": "Sales", "column": "Region"}, {"table": "Sales", "measure": "Total"}],
            "props": {"hidden": false}
        }))
    );
    // the explorer's Product row: Properties selects it alone
    h.state_mut().model_view.select(Some(Sel::Table("Sales".into())));
    steps(&mut h, 2);
    menu(&mut h, "Product", "Properties");
    assert_eq!(h.state().model_view.selection(), [Sel::Table("Product".into())]);
    // the diagram's menu on a measure has it too
    diagram_menu(
        &mut h,
        Sel::Measure {
            table: "Sales".into(),
            name: "Total".into(),
        },
    );
    assert!(h.query_by_label("Unhide all").is_none(), "nothing hidden");
    click_lowest(&mut h, "Properties");
    assert_eq!(
        h.state().model_view.selection(),
        [Sel::Measure {
            table: "Sales".into(),
            name: "Total".into()
        }]
    );
}

/// A measure's Hide in the Model view (G166): the diagram's menu hides it (`measure.set`), the
/// explorer's row unhides it.
#[test]
fn the_model_views_menus_hide_a_measure() {
    let mut h = app_with("en-US", with_hidden);
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 4);
    let hidden = |h: &Harness<'_, App>| {
        snap(h, "/model/tables/0/measures")
            .as_array()
            .and_then(|a| a.iter().find(|m| m["name"] == "Total"))
            .is_some_and(|m| m["hidden"] == json!(true))
    };
    let wait = |h: &mut Harness<'static, App>, want: bool| {
        for _ in 0..200 {
            if hidden(h) == want {
                break;
            }
            h.step();
        }
        assert_eq!(hidden(h), want);
    };
    assert!(hidden(&h));
    let total = Sel::Measure {
        table: "Sales".into(),
        name: "Total".into(),
    };
    diagram_menu(&mut h, total);
    click_lowest(&mut h, "Unhide");
    wait(&mut h, false);
    assert_eq!(
        last_sent(&h, "measure.set"),
        Some(json!({"table": "Sales", "name": "Total", "hidden": false}))
    );
    // the explorer's row (nothing selected: no Properties pane shows the name)
    h.state_mut().model_view.select(None);
    steps(&mut h, 2);
    row(&mut h, "Sales");
    menu(&mut h, "Total", "Hide");
    wait(&mut h, true);
}

/// The cards' options, with nothing selected: each box runs `diagram.set` on the layout shown and
/// follows it; the database of a table's source shows once asked for.
#[test]
fn the_card_options_are_kept_with_the_layout() {
    fn sourced() -> Session {
        let mut s = rich();
        s.execute(
            "table.add",
            &json!({"name": "Orders", "partition": {"source_type": "m", "expression":
                "let Source = Sql.Database(\"srv\", \"Warehouse\"), T = Source{[Schema=\"dbo\", Item=\"Orders\"]}[Data] in T"}}),
        )
        .unwrap();
        s.dirty = false;
        s
    }
    let mut h = app_with("en-US", sourced);
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 4);
    let on = |h: &Harness<'_, App>, name: &str| {
        let n = h.get_by_role_and_label(Role::CheckBox, name);
        n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    let header = "Database in the header";
    assert!(!on(&h, header) && on(&h, "Related columns in a collapsed card"));
    assert!(
        last_sent(&h, "sources.list").is_none(),
        "nothing is read for it before"
    );
    h.get_by_role_and_label(Role::CheckBox, header).click();
    steps(&mut h, 8);
    assert_eq!(last_sent(&h, "diagram.set"), Some(json!({"show_database": true})));
    assert!(on(&h, header));
    let found = h.state().model_view.databases.as_ref().unwrap().1.clone();
    assert_eq!(found.get("Orders").map(String::as_str), Some("Warehouse"));
    assert_eq!(found.len(), 1);
    let reads = |h: &Harness<'_, App>| h.state().sent.iter().filter(|c| c.id == "sources.list").count();
    assert_eq!(reads(&h), 1, "read once");
    // the layout has a name now, and the option is that layout's
    h.get_by_role_and_label(Role::CheckBox, "Related columns first")
        .click();
    steps(&mut h, 8);
    assert_eq!(
        last_sent(&h, "diagram.set"),
        Some(json!({"diagram": "All tables", "related_on_top": true}))
    );
    assert_eq!(snap(&h, "/model/diagram/layouts/0/show_database"), json!(true));
}

/// 200 tables `T000`… of one column.
fn long() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Long"})).unwrap();
    for i in 0..200 {
        let t = format!("T{i:03}");
        s.execute("table.add", &json!({"name": t})).unwrap();
        s.execute(
            "column.add",
            &json!({"table": t, "name": "Key", "data_type": "int64"}),
        )
        .unwrap();
    }
    s.dirty = false;
    s
}

/// The explorer's table rows laid out: their names and places, from the top.
fn laid_out(h: &Harness<'static, App>) -> Vec<(String, egui::Rect)> {
    let left = h.get_by_label("Search the model").rect().min.x;
    let mut rows: Vec<(String, egui::Rect)> = h
        .get_all_by_role(Role::Button)
        .filter_map(|n| Some((n.accesskit_node().label()?, n.rect())))
        .filter(|(name, r)| {
            r.min.x >= left - 8.0 && name.strip_prefix('T').is_some_and(|k| k.parse::<u32>().is_ok())
        })
        .collect();
    rows.sort_by(|a, b| a.1.min.y.total_cmp(&b.1.min.y));
    rows
}

/// A tree longer than its pane lays out the rows in view and a few more; Tab still goes from row
/// to row past them, the tree following, and the wheel shows the others in their places.
#[test]
fn a_long_tree_lays_out_the_rows_in_view() {
    let mut h = app_with("en-US", long);
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 4);
    let first = laid_out(&h);
    assert_eq!(first.first().map(|r| r.0.as_str()), Some("T000"));
    assert!(first.len() < 100, "{} rows laid out", first.len());
    // Shift+click's run of rows still knows them all
    assert_eq!(h.state().model_view.explorer.order.len(), 200);
    let pitch = first[1].1.min.y - first[0].1.min.y;

    h.get_all_by_label("T000")
        .max_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x))
        .unwrap()
        .focus();
    steps(&mut h, 2);
    let screen = h.ctx.content_rect();
    for i in 1..=first.len() + 20 {
        h.key_press(egui::Key::Tab);
        steps(&mut h, 3);
        let name = format!("T{i:03}");
        let id = h.ctx.memory(|m| m.focused()).expect("a focused row");
        let on = laid_out(&h).into_iter().find(|r| r.0 == name);
        let on = on.unwrap_or_else(|| panic!("{name} is not laid out")).1;
        let focused = h.ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.rect));
        assert_eq!(focused.map(|r| r.min), Some(on.min), "the focus is on {name}");
        assert!(screen.contains_rect(on), "{name} is out of sight");
    }

    // by the wheel, far from the focused row: other rows, each at its own place
    let rows = laid_out(&h);
    let at = rows[rows.len() / 2].1;
    h.hover_at(at.center());
    h.event(egui::Event::MouseWheel {
        source: egui::MouseWheelSource::Wheel,
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -1.0e6),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
    });
    steps(&mut h, 40);
    let mut last = laid_out(&h);
    last.retain(|r| r.1.min.y > 0.0);
    assert_eq!(last.last().map(|r| r.0.as_str()), Some("T199"));
    let number = |r: &(String, egui::Rect)| r.0[1..].parse::<f32>().unwrap();
    for r in &last {
        let rows = number(&last[last.len() - 1]) - number(r);
        assert!((last[last.len() - 1].1.min.y - r.1.min.y - rows * pitch).abs() < 1.0);
    }
    // the focused row, out of sight, keeps the focus: Tab goes on from it
    h.key_press(egui::Key::Tab);
    steps(&mut h, 3);
    let next = format!("T{:03}", first.len() + 21);
    let id = h.ctx.memory(|m| m.focused()).expect("the focus is lost");
    let focused = h
        .ctx
        .viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.rect.min));
    let on = laid_out(&h).into_iter().find(|r| r.0 == next).map(|r| r.1.min);
    assert!(on.is_some() && focused == on, "the focus is not on {next}");
}

/// The Properties pane's list of tables (nothing selected) lays out the rows in view only, and Tab still
/// goes from table to table past them.
#[test]
fn the_list_of_tables_lays_out_the_rows_in_view() {
    let mut h = app_with("en-US", long);
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 4);
    let left = h.get_by_label("Search the model").rect().min.x;
    // (the diagram's cards are named by their tables too)
    let pane = h
        .get_by_label("Semantic model · click a table, column or measure")
        .rect()
        .min
        .x
        - 8.0;
    let laid = |h: &Harness<'static, App>| -> Vec<String> {
        h.get_all_by(|n| {
            n.label()
                .is_some_and(|l| l.strip_prefix('T').is_some_and(|k| k.parse::<u32>().is_ok()))
        })
        .filter(|n| n.rect().max.x < left && n.rect().min.x > pane)
        .filter_map(|n| n.accesskit_node().label())
        .collect()
    };
    let first = laid(&h);
    assert!(first.contains(&"T000".to_string()), "{first:?}");
    assert!(first.len() < 100, "{} rows laid out", first.len());
    h.get_all_by_label("T000")
        .find(|n| n.rect().max.x < left && n.rect().min.x > pane)
        .unwrap()
        .focus();
    steps(&mut h, 2);
    let far = first.len() + 20;
    for _ in 0..far {
        h.key_press(egui::Key::Tab);
        steps(&mut h, 3);
    }
    let name = format!("T{far:03}");
    let id = h.ctx.memory(|m| m.focused()).expect("a focused row");
    let focused = h.ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.rect));
    let on = h
        .get_all_by_label(&name)
        .map(|n| n.rect())
        .find(|r| r.max.x < left && r.min.x > pane);
    assert!(
        on.is_some() && focused.map(|r| r.min) == on.map(|r| r.min),
        "{name}"
    );
}

/// The diagram card's menu has the layout's items too, and Select columns gives the table's columns to the
/// Properties pane together.
#[test]
fn a_cards_menu_edits_the_layout_and_selects_its_columns() {
    let mut h = model_view("en-US");
    crate::ribbon::invoke(
        h.state_mut(),
        "diagram.add",
        json!({"name": "Orders", "tables": ["Sales"]}),
    );
    steps(&mut h, 6);
    h.state_mut().model_view.layout = Some("Orders".into());
    steps(&mut h, 6);
    let card_menu = |h: &mut Harness<'static, App>, table: &str, item: &str| {
        let m = &h.state().model_view;
        let d = m.diagram().unwrap();
        let card = d.cards.iter().find(|c| c.name == table).unwrap();
        let at = m.screen_pos(card.rect.center_top() + egui::vec2(0.0, 8.0));
        h.hover_at(at);
        h.step();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
        steps(h, 3);
        h.get_by_label(item).click();
        steps(h, 6);
    };
    card_menu(&mut h, "Sales", "Add related tables");
    let p = last_sent(&h, "diagram.move").expect("Add related tables");
    assert_eq!(
        (&p["diagram"], &p["tables"][0]["table"]),
        (&json!("Orders"), &json!("Product"))
    );
    card_menu(&mut h, "Product", "Remove from layout");
    assert_eq!(
        last_sent(&h, "diagram.remove_tables"),
        Some(json!({"tables": ["Product"], "diagram": "Orders"}))
    );
    card_menu(&mut h, "Sales", "Select columns");
    let picked = h.state().model_view.selection();
    let columns = snap(&h, "/model/tables").as_array().unwrap().clone();
    let sales = columns.iter().find(|t| t["name"] == "Sales").unwrap();
    assert_eq!(picked.len(), sales["columns"].as_array().unwrap().len());
    assert!(picked.len() > 1 && picked.iter().all(|s| matches!(s, Sel::Column { .. })));
}

/// Several relationships, Ctrl+clicked: their shared properties change together, Delete removes them all.
#[test]
fn several_relationships_are_changed_and_deleted_together() {
    let mut h = app_with("en-US", || {
        let mut s = Session::new();
        s.execute("model.new", &json!({"name": "Star"})).unwrap();
        for (name, csv) in [
            ("Sales", "P,C\n1,1\n1,2\n"),
            ("Product", "P\n1\n2\n"),
            ("City", "C\n1\n2\n"),
        ] {
            s.execute("table.import", &json!({"name": name, "csv": csv}))
                .unwrap();
        }
        for (name, from, to) in [
            ("toProduct", "Sales[P]", "Product[P]"),
            ("toCity", "Sales[C]", "City[C]"),
        ] {
            s.execute("relationship.add", &json!({"name": name, "from": from, "to": to}))
                .unwrap();
        }
        s
    });
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 4);
    let m = &mut h.state_mut().model_view;
    m.select(Some(Sel::Table("Sales".into())));
    m.toggle_selected(Sel::Rel(0));
    assert_eq!(
        m.selection(),
        [Sel::Rel(0)],
        "relationships go with relationships only"
    );
    m.toggle_selected(Sel::Rel(1));
    assert_eq!(m.selection(), [Sel::Rel(0), Sel::Rel(1)]);
    steps(&mut h, 3);
    h.get_by_label("2 objects selected");
    h.get_by_label("Make this relationship active").click();
    steps(&mut h, 6);
    let p = last_sent(&h, "model.set_properties").expect("both at once");
    assert_eq!(p["props"], json!({"active": false}));
    let rels = |h: &Harness<'static, App>| snap(h, "/model/relationships").as_array().unwrap().clone();
    assert!(rels(&h).iter().all(|r| r["active"] == false));
    h.state_mut().model_view.toggle_selected(Sel::Rel(0));
    h.state_mut().model_view.toggle_selected(Sel::Rel(0));
    steps(&mut h, 2);
    assert_eq!(h.state().model_view.selection().len(), 2);
    h.key_press(egui::Key::Delete);
    steps(&mut h, 6);
    assert_eq!(rels(&h).len(), 0);
    let p = last_sent(&h, "relationship.remove").unwrap();
    assert_eq!(p["names"].as_array().unwrap().len(), 2);
}
