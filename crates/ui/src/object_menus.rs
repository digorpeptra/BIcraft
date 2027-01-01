//! The model objects' right-click items shared by the Data view and the Model view (docs/gaps.md
//! G166): a table's Refresh data, Edit query, New measure, New column, Hide, Mark as date table,
//! Manage aggregations (G190) and Unhide all; a column's Hide, New group, New quick measure,
//! Rename and Delete; a measure's Hide; a relationship's Properties; a table's, column's or
//! measure's Properties (the Model view's Properties pane on it, [`Extra`]). Each item runs an
//! engine command by id ([`run`]), as the Report view's Data pane does, greyed with the reason
//! when the session cannot run it.
//! Role: edit table column (ui)

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::App;
use crate::i18n::Lang;
use crate::model_view::Sel;

/// One menu item: its command, the parameters it runs with and its text.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: &'static str,
    pub params: Value,
    pub text: &'static str,
}

/// Every command id the items run (the menus' states and the coverage test read it).
pub const IDS: &[&str] = &[
    "model.refresh",
    "query.list",
    "measure.add",
    "column.add",
    "table.set",
    "column.set",
    "measure.set",
    "column.group",
    "measure.quick",
    "column.rename",
    "column.remove",
    "relationship.set",
    crate::aggs_dialog::COMMAND,
    crate::panes::UNHIDE,
];

fn item(id: &'static str, params: Value, text: &'static str) -> Item {
    Item { id, params, text }
}

fn hide_text(hidden: bool, l: Lang) -> &'static str {
    if hidden {
        l.t("Unhide", "Afficher")
    } else {
        l.t("Hide", "Masquer")
    }
}

/// A table's Refresh data and Edit query (the Power Query editor on the table's query).
pub fn table_query_items(table: &str, l: Lang) -> Vec<Item> {
    vec![
        item(
            "model.refresh",
            json!({"tables": [table]}),
            crate::menus::refresh_text(l),
        ),
        item(
            "query.list",
            json!({"query": table}),
            l.t("Edit query", "Modifier la requête"),
        ),
    ]
}

/// A table's New measure, New column, Hide (or Unhide), Mark as date table and Manage
/// aggregations.
pub fn table_model_items(table: &str, hidden: bool, l: Lang) -> Vec<Item> {
    vec![
        item(
            "measure.add",
            json!({"table": table}),
            l.t("New measure", "Nouvelle mesure"),
        ),
        item(
            "column.add",
            json!({"table": table}),
            l.t("New column", "Nouvelle colonne"),
        ),
        item(
            "table.set",
            json!({"name": table, "hidden": !hidden}),
            hide_text(hidden, l),
        ),
        // its dialog asks for the date column
        item(
            "table.set",
            json!({"name": table, "data_category": "Time"}),
            l.t("Mark as date table", "Marquer comme table de dates"),
        ),
        // the Manage aggregations dialog
        item(
            crate::aggs_dialog::COMMAND,
            json!({"table": table}),
            l.t("Manage aggregations", "Gérer les agrégations"),
        ),
    ]
}

/// What the menu item of the Groups dialog says on a column: Edit groups on a group column
/// (`grouped`), New group on any other.
pub fn group_text(grouped: bool, l: Lang) -> &'static str {
    if grouped {
        l.t("Edit groups", "Modifier les groupes")
    } else {
        l.t("New group", "Nouveau groupe")
    }
}

/// Whether column `column` of table `table` of the snapshot's model `model` is a group column.
pub fn is_group(model: &Value, table: &str, column: &str) -> bool {
    named(model.get("tables"), table)
        .and_then(|t| named(t.get("columns"), column))
        .is_some_and(|c| c.get("group").is_some_and(|g| !g.is_null()))
}

/// A column's Hide (or Unhide) and New group, or Edit groups on a group column (`grouped`; the
/// Groups dialog).
pub fn column_items(table: &str, column: &str, hidden: bool, grouped: bool, l: Lang) -> Vec<Item> {
    vec![
        item(
            "column.set",
            json!({"table": table, "name": column, "hidden": !hidden}),
            hide_text(hidden, l),
        ),
        item(
            "column.group",
            json!({"table": table, "column": column}),
            group_text(grouped, l),
        ),
    ]
}

/// A column's New quick measure (the dialog, the column as its base), Rename and Delete (their
/// forms ask for the new name and confirm), as the Report view's Data pane has them.
pub fn column_edit_items(table: &str, column: &str, l: Lang) -> Vec<Item> {
    let at = json!({"table": table, "name": column});
    let mut rename = at.clone();
    rename["update_report"] = json!(true);
    vec![
        item(
            crate::quick_dialog::QUICK,
            json!({"base": crate::panes::column_text(table, column)}),
            l.t("New quick measure", "Nouvelle mesure rapide"),
        ),
        item("column.rename", rename, l.t("Rename", "Renommer")),
        item(
            "column.remove",
            at,
            l.t("Delete from model", "Supprimer du modèle"),
        ),
    ]
}

/// A measure's Hide (or Unhide).
pub fn measure_items(table: &str, measure: &str, hidden: bool, l: Lang) -> Vec<Item> {
    vec![item(
        "measure.set",
        json!({"table": table, "name": measure, "hidden": !hidden}),
        hide_text(hidden, l),
    )]
}

/// The states of the items' commands in the session.
pub fn states(app: &App) -> HashMap<&'static str, Result<(), String>> {
    IDS.iter()
        .map(|id| (*id, crate::ribbon::state(app, id)))
        .collect()
}

/// The state of `id` in `states` (an unknown id is not available).
pub fn state_in(states: &HashMap<&'static str, Result<(), String>>, id: &str) -> Result<(), String> {
    states
        .get(id)
        .cloned()
        .unwrap_or_else(|| Err("not available".into()))
}

/// The items `items`, greyed with the reason `state` gives; returns the one clicked (the menu
/// closes).
pub fn show(
    ui: &mut egui::Ui,
    items: &[Item],
    state: impl Fn(&str) -> Result<(), String>,
    l: Lang,
) -> Option<(&'static str, Value)> {
    let mut picked = None;
    for it in items {
        if crate::menus::item(ui, it.text, &state(it.id), l) {
            picked = Some((it.id, it.params.clone()));
            ui.close();
        }
    }
    picked
}

fn named<'a>(list: Option<&'a Value>, name: &str) -> Option<&'a Value> {
    list?
        .as_array()?
        .iter()
        .find(|x| x.get("name").and_then(Value::as_str) == Some(name))
}

fn hidden(v: Option<&Value>) -> bool {
    v.and_then(|x| x.get("hidden"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Whether table `table` (or its column `column`) of the snapshot's model `model` is hidden.
pub fn is_hidden(model: &Value, table: &str, column: Option<&str>) -> bool {
    let t = named(model.get("tables"), table);
    match column {
        None => hidden(t),
        Some(c) => hidden(t.and_then(|t| named(t.get("columns"), c))),
    }
}

/// Whether measure `measure` of table `table` of the snapshot's model `model` is hidden.
pub fn is_measure_hidden(model: &Value, table: &str, measure: &str) -> bool {
    hidden(named(model.get("tables"), table).and_then(|t| named(t.get("measures"), measure)))
}

/// The model diagram's items for the selection, after the registry's ([`crate::menus::model_menu`]):
/// a table's New measure, New column, Hide and Mark as date table, a column's Hide and New group,
/// a measure's Hide, a relationship's Properties. Returns the item clicked.
pub fn model_menu(
    ui: &mut egui::Ui,
    l: Lang,
    sel: Option<&Sel>,
    states: &HashMap<&'static str, Result<(), String>>,
    model: &Value,
) -> Option<(&'static str, Value)> {
    let items = match sel {
        Some(Sel::Table(t)) => table_model_items(t, is_hidden(model, t, None), l),
        Some(Sel::Column { table, name }) => {
            let hidden = is_hidden(model, table, Some(name));
            column_items(table, name, hidden, is_group(model, table, name), l)
        }
        Some(Sel::Measure { table, name }) => {
            measure_items(table, name, is_measure_hidden(model, table, name), l)
        }
        Some(Sel::Rel(i)) => model
            .get("relationships")
            .and_then(Value::as_array)
            .and_then(|a| a.get(*i))
            .filter(|r| r.is_object())
            .map(|r| {
                vec![item(
                    "relationship.set",
                    crate::model_view::rel_values(r),
                    l.t("Properties", "Propriétés"),
                )]
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    if items.is_empty() {
        return None;
    }
    ui.separator();
    show(ui, &items, |id| state_in(states, id), l)
}

/// A table's Select columns and Select measures, those it has: the objects of the one clicked, for the
/// properties they share.
pub fn select_items(ui: &mut egui::Ui, model: &Value, table: &str, l: Lang) -> Option<Vec<Sel>> {
    let t = named(model.get("tables"), table)?;
    let names = |k: &str| -> Vec<String> {
        crate::diagram::objects(t, k)
            .filter_map(|(_, x)| x.get("name").and_then(Value::as_str))
            .map(str::to_string)
            .collect()
    };
    let mut picked = None;
    let mut any = false;
    for (k, text) in [
        ("columns", l.t("Select columns", "Sélectionner les colonnes")),
        ("measures", l.t("Select measures", "Sélectionner les mesures")),
    ] {
        let names = names(k);
        if names.is_empty() {
            continue;
        }
        any = true;
        if ui.button(text).clicked() {
            let table = table.to_string();
            let sel = |name: String| match k {
                "columns" => Sel::Column {
                    table: table.clone(),
                    name,
                },
                _ => Sel::Measure {
                    table: table.clone(),
                    name,
                },
            };
            picked = Some(names.into_iter().map(sel).collect());
            ui.close();
        }
    }
    if any {
        ui.separator();
    }
    picked
}

/// Whether [`run`] takes item (`id`, `params`) rather than the registry's default way (a model
/// menu's pick goes through it, `App::explorer_form`).
pub fn owns(id: &str, params: &Value) -> bool {
    matches!(id, "query.list" | "relationship.set" | "column.add")
        || params.get("hidden").is_some()
        || params.get("data_category").is_some()
}

/// Runs an item: Hide and Unhide at once, Mark as date table in its dialog (for the date
/// column), New column in the formula bar, Edit query in the Power Query editor on the table's
/// query, Properties in the Edit relationship window; the others as their buttons do (New
/// measure in the formula bar, New group in the Groups dialog, Refresh data at once).
pub fn run(app: &mut App, id: &'static str, params: Value) {
    if let Err(why) = crate::ribbon::state(app, id) {
        app.status = crate::tr!(app.lang, "Unavailable: {why}", "Indisponible : {why}", why);
        return;
    }
    let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    match id {
        "query.list" => crate::pq_editor::open_on(app, text("query")),
        "relationship.set" => crate::relationships_dialog::edit(app, &params),
        "column.add" => crate::formula::new_column(app, text("table")),
        _ if id == crate::panes::UNHIDE || params.get("hidden").is_some() => {
            app.run(crate::actions::Call { id, params }, crate::app::Then::Nothing);
        }
        _ if params.get("data_category").is_some() => {
            crate::mark_date_dialog::open(app, params.get("name").and_then(Value::as_str));
        }
        _ => crate::ribbon::invoke(app, id, params),
    }
}

/// A pick that is not one of [`Item`]: a table's Unhide all (one `model.set_properties` over its
/// hidden columns, measures and hierarchies, as the Report view's Data pane sends it, so one
/// undo step), or an object's Properties (the Model view, with the object selected alone and its
/// Properties pane shown).
#[derive(Debug, Clone, PartialEq)]
pub enum Extra {
    /// `model.set_properties`'s params.
    UnhideAll(Value),
    Properties(Sel),
    /// A display folder's item ([`crate::folder_menu`]).
    Folder(crate::folder_menu::FolderAct),
    /// `tmdl.script`'s params: the script goes to the clipboard.
    CopyTmdl(Value),
}

/// A table's Unhide all, when it has hidden columns, measures or hierarchies; greyed with the
/// reason when the session cannot run its command. Returns it when clicked (the menu closes).
pub fn unhide_all_item(
    ui: &mut egui::Ui,
    model: &Value,
    table: &str,
    state: impl Fn(&str) -> Result<(), String>,
    l: Lang,
) -> Option<Extra> {
    let params = named(model.get("tables"), table).and_then(crate::panes::unhide_all)?;
    let st = state(crate::panes::UNHIDE);
    if crate::menus::item(ui, l.t("Unhide all", "Tout afficher"), &st, l) {
        ui.close();
        return Some(Extra::UnhideAll(params));
    }
    None
}

/// An object's Properties: returns it when clicked (the menu closes).
pub fn properties_item(ui: &mut egui::Ui, sel: Sel, l: Lang) -> Option<Extra> {
    if ui.button(l.t("Properties", "Propriétés")).clicked() {
        ui.close();
        return Some(Extra::Properties(sel));
    }
    None
}

/// A table's Unhide all and Properties, a column's or measure's Properties, for the Model
/// diagram's selection (after [`model_menu`]'s items).
pub fn model_extras(
    ui: &mut egui::Ui,
    l: Lang,
    sel: Option<&Sel>,
    states: &HashMap<&'static str, Result<(), String>>,
    model: &Value,
) -> Option<Extra> {
    let sel = sel.filter(|x| matches!(x, Sel::Table(_) | Sel::Column { .. } | Sel::Measure { .. }))?;
    let mut picked = None;
    if let Sel::Table(t) = sel {
        picked = unhide_all_item(ui, model, t, |id| state_in(states, id), l);
    }
    properties_item(ui, sel.clone(), l).or(picked)
}

/// Runs an [`Extra`]: Unhide all's command at once, as Hide's ([`run`]); Properties shows the
/// Model view with the object selected alone, its Properties pane on it.
pub fn run_extra(app: &mut App, x: Extra) {
    match x {
        Extra::UnhideAll(p) => run(app, crate::panes::UNHIDE, p),
        Extra::Properties(sel) => {
            app.model_view.select(Some(sel));
            app.backstage = None;
            app.show_tab(crate::app::Tab::Model);
        }
        Extra::Folder(act) => crate::folder_menu::run(app, act),
        Extra::CopyTmdl(p) => crate::tmdl_view::copy_script(app, p),
    }
}
