//! Manage aggregations (a table's menu in the Data panes of the Report, Data and Model views, and
//! on the model diagram; G190): the aggregation table's columns in rows, each with its
//! Summarization, Detail table and Detail column, filled from the snapshot's `aggregation` of each
//! column, and the table's precedence; Clear empties every row. Apply all runs
//! `table.set_aggregations` once with every row; the dialog stays open on a refusal and shows the
//! command's reason under the rows (the rules live in the engine only,
//! `crates/engine/src/user_aggs.rs`).
//! Role: edit aggregation (ui)

use egui::RichText;
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

pub const COMMAND: &str = "table.set_aggregations";
/// The summarizations, as the command names them ("": none).
pub const SUMMARIZATIONS: &[&str] = &["", "count", "groupBy", "max", "min", "sum", "countTableRows"];
/// Most columns and tables the dialog lists.
const MAX_LISTED: usize = 2_000;

/// One column of the aggregation table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub column: String,
    pub data_type: String,
    /// One of [`SUMMARIZATIONS`].
    pub summarization: &'static str,
    pub base_table: String,
    pub base_column: String,
}

/// The dialog while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dialog {
    pub table: String,
    pub precedence: String,
    pub rows: Vec<Row>,
    /// The command's refusal of the last Apply.
    pub problem: Option<String>,
    /// An Apply is on its way.
    pub busy: bool,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

fn tables(app: &App) -> Vec<Value> {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .map(|a| a.iter().take(MAX_LISTED).cloned().collect())
        .unwrap_or_default()
}

fn columns(t: &Value) -> impl Iterator<Item = &Value> {
    t.get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_LISTED)
}

/// A summarization's name as the dialog shows it.
pub fn summarization_text(summ: &str, l: Lang) -> &'static str {
    match summ {
        "count" => l.t("Count", "Nombre"),
        "groupBy" => l.t("Group by", "Regrouper par"),
        "max" => "Max",
        "min" => "Min",
        "sum" => l.t("Sum", "Somme"),
        "countTableRows" => l.t("Count table rows", "Nombre de lignes de la table"),
        _ => l.t("(none)", "(aucune)"),
    }
}

/// The table's menu › Manage aggregations (no `columns` given) opens the dialog.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    if id != COMMAND || params.get("columns").is_some() {
        return false;
    }
    let Some(table) = params.get("table").and_then(Value::as_str) else {
        return false;
    };
    open(app, table);
    true
}

/// Opens the dialog on `table`, filled from its columns' aggregations.
pub fn open(app: &mut App, table: &str) {
    let all = tables(app);
    let Some(t) = all.iter().find(|t| s(t, "name") == table) else {
        return;
    };
    let rows = columns(t)
        .map(|c| {
            let a = c.get("aggregation").cloned().unwrap_or(Value::Null);
            let summ = SUMMARIZATIONS
                .iter()
                .copied()
                .find(|x| !x.is_empty() && *x == s(&a, "summarization"))
                .unwrap_or("");
            Row {
                column: s(c, "name").to_string(),
                data_type: s(c, "data_type").to_string(),
                summarization: summ,
                base_table: s(&a, "base_table").to_string(),
                base_column: s(&a, "base_column").to_string(),
            }
        })
        .collect();
    let precedence = t
        .get("aggregation_precedence")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .to_string();
    app.cmd.aggs = Some(Dialog {
        table: table.to_string(),
        precedence,
        rows,
        problem: None,
        busy: false,
    });
}

/// The call Apply sends: every row (a row without a summarization removes its mapping).
pub fn call(d: &Dialog) -> Call {
    let columns: Vec<Value> = d
        .rows
        .iter()
        .map(|r| {
            if r.summarization.is_empty() {
                return json!({"column": r.column, "summarization": "none"});
            }
            let mut e = json!({"column": r.column, "summarization": r.summarization});
            if !r.base_table.is_empty() {
                e["base_table"] = json!(r.base_table);
            }
            if r.summarization != "countTableRows" && !r.base_column.is_empty() {
                e["base_column"] = json!(r.base_column);
            }
            e
        })
        .collect();
    let mut params = json!({"table": d.table, "columns": columns});
    // a precedence that is not a number goes as text: the command says why it refuses it
    let p = d.precedence.trim();
    if !p.is_empty() {
        params["precedence"] = p.parse::<i64>().map_or_else(|_| json!(p), |n| json!(n));
    }
    Call { id: COMMAND, params }
}

/// The answer of Apply: closes the dialog, or shows the refusal in it.
pub fn answer(app: &mut App, r: Result<Value, String>) {
    let l = app.lang;
    match r {
        Ok(v) => {
            let n = v
                .get("aggregations")
                .and_then(Value::as_object)
                .map_or(0, serde_json::Map::len);
            app.status = crate::tr!(
                l,
                "Aggregations of {table}: {n}",
                "Agrégations de {table} : {n}",
                table = s(&v, "table"),
                n
            );
            app.cmd.aggs = None;
        }
        Err(e) => {
            let e = crate::app::clip(&e, 600);
            match app.cmd.aggs.as_mut() {
                Some(d) => {
                    d.problem = Some(e);
                    d.busy = false;
                }
                None => app.error = Some(e),
            }
        }
    }
}

/// A combo box named `label` choosing one of `options` (value, text) into `value`.
fn pick(
    ui: &mut egui::Ui,
    id: (&str, usize),
    label: &str,
    value: &mut String,
    options: &[(String, String)],
    enabled: bool,
    why: &str,
) {
    let shown = options
        .iter()
        .find(|(v, _)| v == value)
        .map_or_else(|| value.clone(), |(_, t)| t.clone());
    ui.add_enabled_ui(enabled, |ui| {
        let r = egui::ComboBox::from_id_salt(id)
            .selected_text(crate::app::clip(&shown, 28))
            .width(150.0)
            .show_ui(ui, |ui| {
                for (v, t) in options {
                    if ui.selectable_label(value == v, crate::app::clip(t, 40)).clicked() {
                        value.clone_from(v);
                    }
                }
            });
        r.response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, format!("{label}: {shown}"))
        });
        r.response.why(enabled, why);
    });
}

/// Draws the dialog when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.aggs.take() else {
        return;
    };
    let l = app.lang;
    let all = tables(app);
    if !all.iter().any(|t| s(t, "name") == d.table) {
        return;
    }
    let state = crate::ribbon::state(app, COMMAND);
    let mut open = true;
    let mut close = false;
    let mut apply = false;
    egui::Window::new(l.t("Manage aggregations", "Gérer les agrégations"))
        .id(egui::Id::unique("bicraft-manage-aggregations"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 720.0);
            let t = Tokens::get(ui.ctx());
            widgets::dialog_body(ui, "bicraft-aggs-body", |ui| {
                ui.horizontal(|ui| {
                    ui.label(l.t("Aggregation table", "Table d'agrégation"));
                    ui.label(RichText::new(&d.table).strong());
                    ui.add_space(24.0);
                    let text = l.t("Precedence", "Priorité");
                    let lr = ui.label(text);
                    ui.add(
                        crate::text_box::TextEdit::singleline(&mut d.precedence)
                            .char_limit(10)
                            .desired_width(60.0),
                    )
                    .labelled_by(lr.id);
                });
                ui.add_space(6.0);
                let heads @ [_, h_summ, h_table, h_column] = [
                    l.t("Aggregation column", "Colonne d'agrégation"),
                    l.t("Summarization", "Synthèse"),
                    l.t("Detail table", "Table de détails"),
                    l.t("Detail column", "Colonne de détails"),
                ];
                let summ_options: Vec<(String, String)> = SUMMARIZATIONS
                    .iter()
                    .map(|x| ((*x).to_string(), summarization_text(x, l).to_string()))
                    .collect();
                let table_options: Vec<(String, String)> = all
                    .iter()
                    .map(|x| s(x, "name").to_string())
                    .filter(|n| *n != d.table)
                    .map(|n| (n.clone(), n))
                    .collect();
                let no_summ = l.t(
                    "Choose a summarization first.",
                    "Choisissez d'abord une synthèse.",
                );
                egui::ScrollArea::vertical()
                    .id_salt("bicraft-aggs-rows")
                    .max_height(360.0)
                    .show(ui, |ui| {
                        egui::Grid::new("bicraft-aggs-grid")
                            .num_columns(4)
                            .spacing(egui::vec2(10.0, 6.0))
                            .show(ui, |ui| {
                                for h in heads {
                                    ui.label(RichText::new(h).font(theme::bold(13.0)));
                                }
                                ui.end_row();
                                for (i, r) in d.rows.iter_mut().enumerate() {
                                    ui.label(&r.column);
                                    let mut summ = r.summarization.to_string();
                                    pick(
                                        ui,
                                        ("bicraft-aggs-summ", i),
                                        &format!("{h_summ} ({})", r.column),
                                        &mut summ,
                                        &summ_options,
                                        true,
                                        "",
                                    );
                                    r.summarization =
                                        SUMMARIZATIONS.iter().copied().find(|x| *x == summ).unwrap_or("");
                                    let on = !r.summarization.is_empty();
                                    pick(
                                        ui,
                                        ("bicraft-aggs-table", i),
                                        &format!("{h_table} ({})", r.column),
                                        &mut r.base_table,
                                        &table_options,
                                        on,
                                        no_summ,
                                    );
                                    let column_options: Vec<(String, String)> = all
                                        .iter()
                                        .find(|x| s(x, "name") == r.base_table)
                                        .map(|x| {
                                            columns(x)
                                                .map(|c| {
                                                    let n = s(c, "name").to_string();
                                                    (n.clone(), n)
                                                })
                                                .collect()
                                        })
                                        .unwrap_or_default();
                                    pick(
                                        ui,
                                        ("bicraft-aggs-column", i),
                                        &format!("{h_column} ({})", r.column),
                                        &mut r.base_column,
                                        &column_options,
                                        on && r.summarization != "countTableRows",
                                        if on {
                                            l.t(
                                                "Counting rows takes no column.",
                                                "Compter les lignes ne prend pas de colonne.",
                                            )
                                        } else {
                                            no_summ
                                        },
                                    );
                                    ui.end_row();
                                }
                            });
                    });
                if let Some(why) = &d.problem {
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
                        crate::icons::paint(ui.painter(), rect, crate::icons::Icon::Warning, t.text, false);
                        ui.label(RichText::new(why).color(t.text));
                    });
                }
            });
            let reason = state
                .clone()
                .err()
                .unwrap_or_else(|| l.t("Applying…", "Application…").to_string());
            let primary = widgets::Primary {
                label: l.t("Apply all", "Tout appliquer"),
                enabled: state.is_ok() && !d.busy,
                why: &reason,
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |ui| {
                // Clear empties every row (Apply all then removes the mappings)
                if ui
                    .add(egui::Button::new(l.t("Clear", "Effacer")).min_size(egui::vec2(72.0, 24.0)))
                    .clicked()
                {
                    for r in &mut d.rows {
                        r.summarization = "";
                        r.base_table.clear();
                        r.base_column.clear();
                    }
                }
            });
            apply |= footer.ok();
            close |= footer.cancel.clicked();
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    if apply {
        d.problem = None;
        d.busy = app.run(call(&d), Then::Aggs);
    }
    app.cmd.aggs = (open && !close).then_some(d);
}
