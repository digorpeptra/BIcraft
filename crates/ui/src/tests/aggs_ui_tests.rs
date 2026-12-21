//! Manage aggregations (egui_kittest, no GPU): a table's menu in the Model view's Data pane opens
//! the dialog, filled from the columns' aggregations; Apply all sends `table.set_aggregations`
//! once with every row and closes; a refusal of the command stays in the dialog, shown under the
//! rows; English and French.

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{steps, wait};
use super::model_sec_ui_tests::{app_with, last_sent};
use crate::App;

const SQL: &str =
    "let Source = Sql.Database(\"srv.example\", \"db\"), T = Source{[Schema=\"dbo\",Item=\"T\"]}[Data] in T";

/// Sales (DirectQuery: ProductKey, Amount); Agg (Import: ProductKey, Amount, Label), its
/// ProductKey already grouping by Sales[ProductKey].
fn session() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    s.execute(
        "table.add",
        &json!({"name": "Sales", "partition": {"source_type": "m", "expression": SQL}}),
    )
    .unwrap();
    for (c, ty) in [("ProductKey", "int64"), ("Amount", "double")] {
        s.execute(
            "column.add",
            &json!({"table": "Sales", "name": c, "data_type": ty}),
        )
        .unwrap();
    }
    s.execute(
        "table.set_storage_mode",
        &json!({"table": "Sales", "mode": "directQuery"}),
    )
    .unwrap();
    s.execute(
        "table.import",
        &json!({"name": "Agg", "m": "#table(type table [ProductKey = Int64.Type, Amount = number, Label = text], {{1, 2.5, \"a\"}})"}),
    )
    .unwrap();
    s.execute(
        "table.set_aggregations",
        &json!({"table": "Agg", "columns": [{"column": "ProductKey", "summarization": "groupBy", "base_table": "Sales", "base_column": "ProductKey"}]}),
    )
    .unwrap();
    s.execute("report.new", &json!({})).unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn aggregation(h: &Harness<'_, App>, column: &str) -> Value {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .and_then(|a| a.iter().find(|t| t["name"] == "Agg"))
        .and_then(|t| t["columns"].as_array())
        .and_then(|a| a.iter().find(|c| c["name"] == column))
        .and_then(|c| c.get("aggregation"))
        .cloned()
        .unwrap_or(Value::Null)
}

/// A primary click at `pos`.
fn click_at(h: &mut Harness<'_, App>, pos: egui::Pos2) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    steps(h, 3);
}

/// A right click on the Agg table in the Model view's Data pane, then its item `item`.
fn table_menu(h: &mut Harness<'_, App>, item: &str) {
    h.state_mut().model_view.explorer.tab = crate::model_explorer::Tab::Data;
    steps(h, 3);
    let row = h
        .get_all_by_label("Agg")
        .map(|n| n.rect())
        .max_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .expect("the Agg table in the Data pane");
    super::backstage_tests::right_click(h, row.center());
    let at = h
        .get_all_by_label(item)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap_or_else(|| panic!("no menu item `{item}`"));
    click_at(h, at.center());
}

#[test]
fn the_menu_opens_the_dialog_filled_and_apply_all_writes_the_aggregations() {
    let mut h = app_with("en", session);
    table_menu(&mut h, "Manage aggregations");
    let d = h.state().cmd.aggs.clone().expect("the dialog");
    assert_eq!(d.table, "Agg");
    let rows: Vec<_> = d
        .rows
        .iter()
        .map(|r| {
            (
                r.column.as_str(),
                r.summarization,
                r.base_table.as_str(),
                r.base_column.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("ProductKey", "groupBy", "Sales", "ProductKey"),
            ("Amount", "", "", ""),
            ("Label", "", "", ""),
        ]
    );
    // opening sends nothing; each picker is named by its column's header first
    assert!(last_sent(&h, "table.set_aggregations").is_none());
    h.get_by_role_and_label(Role::ComboBox, "Summarization (ProductKey): Group by");
    h.get_by_role_and_label(Role::ComboBox, "Detail table (ProductKey): Sales");
    // Amount: Sum of Sales[Amount], picked in the dialog's lists
    let summ = h
        .get_by_role_and_label(Role::ComboBox, "Summarization (Amount): (none)")
        .rect();
    click_at(&mut h, summ.center());
    let sum = h.get_by_label("Sum").rect();
    click_at(&mut h, sum.center());
    assert_eq!(h.state().cmd.aggs.as_ref().unwrap().rows[1].summarization, "sum");
    if let Some(d) = h.state_mut().cmd.aggs.as_mut() {
        d.rows[1].base_table = "Sales".into();
        d.rows[1].base_column = "Amount".into();
    }
    steps(&mut h, 2);
    h.get_by_role_and_label(Role::ComboBox, "Detail column (Amount): Amount");
    h.get_by_label("Apply all").click();
    wait(&mut h, "the aggregation", |h| {
        aggregation(h, "Amount")["summarization"] == "sum"
    });
    assert_eq!(
        last_sent(&h, "table.set_aggregations"),
        Some(json!({"table": "Agg", "precedence": 0, "columns": [
            {"column": "ProductKey", "summarization": "groupBy", "base_table": "Sales", "base_column": "ProductKey"},
            {"column": "Amount", "summarization": "sum", "base_table": "Sales", "base_column": "Amount"},
            {"column": "Label", "summarization": "none"},
        ]}))
    );
    assert!(h.state().cmd.aggs.is_none(), "the dialog closes");
}

#[test]
fn a_refusal_stays_in_the_dialog_in_french() {
    let mut h = app_with("fr", session);
    table_menu(&mut h, "Gérer les agrégations");
    assert!(h.state().cmd.aggs.is_some());
    // a text column cannot sum a number column
    if let Some(d) = h.state_mut().cmd.aggs.as_mut() {
        d.rows[2].summarization = "sum";
        d.rows[2].base_table = "Sales".into();
        d.rows[2].base_column = "Amount".into();
    }
    steps(&mut h, 2);
    h.get_by_label("Tout appliquer").click();
    wait(&mut h, "the refusal", |h| {
        h.state().cmd.aggs.as_ref().is_some_and(|d| d.problem.is_some())
    });
    let why = h.state().cmd.aggs.clone().unwrap().problem.unwrap();
    assert!(why.contains("same data type"), "{why}");
    steps(&mut h, 2);
    h.get_by_label(&why);
    // nothing written; Effacer empties every row; Annuler closes
    assert_eq!(aggregation(&h, "Label"), Value::Null);
    h.get_by_label("Effacer").click();
    steps(&mut h, 2);
    assert!(
        h.state()
            .cmd
            .aggs
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .all(|r| r.summarization.is_empty() && r.base_table.is_empty())
    );
    h.get_by_label("Annuler").click();
    steps(&mut h, 2);
    assert!(h.state().cmd.aggs.is_none());
}
