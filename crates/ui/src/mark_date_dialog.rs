//! Mark as date table (Modeling › Calendars, a table's menus): the table, its date column, what
//! the column must hold and, under each column that cannot be chosen, why. The date columns'
//! values are read with one DAX query (`dax.evaluate`); without data to read, the columns are
//! offered and the command says what it could not check. Mark runs `table.set {data_category:
//! Time, key_column}`, which checks the values again (`date_table.rs` in the engine). Unmark, on a
//! table marked, runs `table.set {data_category: null}`, which clears its key too.
//!
//! Role: edit table date (ui)

use std::collections::BTreeMap;

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets::{self, Why};

pub const COMMAND: &str = "table.set";
/// Most columns the dialog lists.
const MAX_LISTED: usize = 500;
/// Most date columns whose values are read.
const MAX_READ: usize = 40;

/// What the dialog waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// The values of this table's date columns.
    Values(String),
    /// Mark, on this table.
    Mark(String),
    /// Unmark, on this table.
    Unmark(String),
}

/// Why a column cannot mark its table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    NotADate,
    NoRows,
    Blank,
    Times,
    Duplicate,
    Gap,
}

impl Fault {
    fn text(self, l: Lang) -> &'static str {
        match self {
            Fault::NotADate => l.t("Not a date column", "Pas une colonne de dates"),
            Fault::NoRows => l.t("The table has no rows", "La table n'a pas de lignes"),
            Fault::Blank => l.t("Has blank values", "Contient des valeurs vides"),
            Fault::Times => l.t(
                "Its times of day are not all the same",
                "Ses heures ne sont pas toutes les mêmes",
            ),
            Fault::Duplicate => l.t(
                "Has the same date more than once",
                "Contient plusieurs fois la même date",
            ),
            Fault::Gap => l.t("Days are missing", "Il manque des jours"),
        }
    }
}

/// What the values of the table's date columns say.
#[derive(Debug, PartialEq)]
pub enum Values {
    Reading,
    /// The columns read, by name.
    Read(BTreeMap<String, Result<(), Fault>>),
    /// They could not be read.
    Unread,
}

/// The open dialog.
#[derive(Debug, PartialEq)]
pub struct Dialog {
    pub table: String,
    pub column: Option<String>,
    pub values: Values,
    /// Mark or Unmark was refused: the command's error.
    pub problem: Option<String>,
    /// Mark or Unmark waits for its answer.
    pub running: bool,
}

/// A column of the table: its name, whether it is a date, whether it is the table's key.
struct Col {
    name: String,
    date: bool,
    key: bool,
}

fn tables(app: &App) -> &[Value] {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn name_of(v: &Value) -> &str {
    v.get("name").and_then(Value::as_str).unwrap_or_default()
}

/// The tables offered: not those of auto date/time.
fn table_names(app: &App) -> Vec<String> {
    tables(app)
        .iter()
        .map(name_of)
        .filter(|n| !n.starts_with("LocalDateTable_") && !n.starts_with("DateTableTemplate_"))
        .map(str::to_string)
        .collect()
}

fn columns(app: &App, table: &str) -> Vec<Col> {
    tables(app)
        .iter()
        .find(|t| name_of(t) == table)
        .and_then(|t| t.get("columns"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_LISTED)
        .map(|c| Col {
            name: name_of(c).to_string(),
            date: c.get("data_type").and_then(Value::as_str) == Some("dateTime"),
            key: c.get("is_key").and_then(Value::as_bool) == Some(true),
        })
        .collect()
}

/// Whether `table` is marked as a date table.
fn marked(app: &App, table: &str) -> bool {
    tables(app)
        .iter()
        .any(|t| name_of(t) == table && t.get("date_table").and_then(Value::as_bool) == Some(true))
}

/// Opens the dialog on `table`, else on the first table with a date column.
pub fn open(app: &mut App, table: Option<&str>) {
    let names = table_names(app);
    let table = table
        .and_then(|t| names.iter().find(|n| n.as_str() == t))
        .or_else(|| names.iter().find(|n| columns(app, n).iter().any(|c| c.date)))
        .or_else(|| names.first())
        .cloned()
        .unwrap_or_default();
    read(app, table);
}

/// Shows `table` and asks for the values of its date columns.
fn read(app: &mut App, table: String) {
    let cols = columns(app, &table);
    let dates: Vec<&str> = cols
        .iter()
        .filter(|c| c.date)
        .map(|c| c.name.as_str())
        .take(MAX_READ)
        .collect();
    let mut values = Values::Read(BTreeMap::new());
    if !dates.is_empty() {
        let call = Call {
            id: crate::dax_query::RUN,
            params: json!({"query": query(&table, &dates), "max_rows": 1}),
        };
        let asked = crate::ribbon::state(app, call.id).is_ok()
            && app.run(call, Then::MarkDate(Step::Values(table.clone())));
        values = if asked { Values::Reading } else { Values::Unread };
    }
    let mut d = Dialog {
        table,
        column: None,
        values,
        problem: None,
        running: false,
    };
    d.column = choice(&cols, &d.values);
    app.cmd.mark_date = Some(d);
}

/// The column chosen at first: the table's key, else the first that qualifies.
fn choice(cols: &[Col], values: &Values) -> Option<String> {
    let good = |c: &&Col| fault(c, values).is_none();
    cols.iter()
        .filter(good)
        .find(|c| c.key)
        .or_else(|| cols.iter().find(good))
        .map(|c| c.name.clone())
}

/// Why `c` cannot be chosen, as far as is known.
fn fault(c: &Col, values: &Values) -> Option<Fault> {
    if !c.date {
        return Some(Fault::NotADate);
    }
    match values {
        Values::Read(m) => m.get(&c.name).and_then(|r| r.err()),
        Values::Reading | Values::Unread => None,
    }
}

/// One row with what the checks need of each column of `dates`.
fn query(table: &str, dates: &[&str]) -> String {
    let t = format!("'{}'", table.replace('\'', "''"));
    let mut q = format!("EVALUATE ROW(\"rows\", COUNTROWS({t})");
    for (i, c) in dates.iter().enumerate() {
        let c = format!("{t}[{}]", c.replace(']', "]]"));
        q.push_str(&format!(
            ", \"filled{i}\", COUNT({c}), \"distinct{i}\", DISTINCTCOUNT({c}), \
             \"first{i}\", INT(MIN({c})), \"last{i}\", INT(MAX({c})), \
             \"early{i}\", MINX({t}, {c} - INT({c})) * 1, \"late{i}\", MAXX({t}, {c} - INT({c})) * 1"
        ));
    }
    q.push(')');
    q
}

/// The engine's rules (`check_dates`) over the answer of [`query`] for its column `i`; `None`: the
/// answer does not say.
fn verdict(row: &Value, i: usize) -> Option<Result<(), Fault>> {
    let n = |k: &str| {
        row.get(format!("[{k}{i}]"))
            .or_else(|| row.get(format!("{k}{i}")))
            .and_then(Value::as_f64)
    };
    let rows = row
        .get("[rows]")
        .or_else(|| row.get("rows"))
        .map(|v| v.as_f64().unwrap_or(0.0))?;
    if rows < 1.0 {
        return Some(Err(Fault::NoRows));
    }
    if n("filled").unwrap_or(0.0) < rows {
        return Some(Err(Fault::Blank));
    }
    if (n("late")? - n("early")?).abs() > 1e-9 {
        return Some(Err(Fault::Times));
    }
    if n("distinct")? < rows {
        return Some(Err(Fault::Duplicate));
    }
    if n("last")? - n("first")? + 1.0 > rows {
        return Some(Err(Fault::Gap));
    }
    Some(Ok(()))
}

/// The answer of a step.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    match step {
        Step::Values(table) => {
            let cols = columns(app, &table);
            let Some(d) = app.cmd.mark_date.as_mut().filter(|d| d.table == table) else {
                return;
            };
            let read: Option<BTreeMap<_, _>> = r.ok().and_then(|v| {
                let row = v.pointer("/results/0/rows/0")?.clone();
                cols.iter()
                    .filter(|c| c.date)
                    .take(MAX_READ)
                    .enumerate()
                    .map(|(i, c)| Some((c.name.clone(), verdict(&row, i)?)))
                    .collect()
            });
            d.values = read.map_or(Values::Unread, Values::Read);
            let kept = cols
                .iter()
                .any(|c| d.column.as_ref() == Some(&c.name) && fault(c, &d.values).is_none());
            if !kept {
                d.column = choice(&cols, &d.values);
            }
        }
        Step::Mark(table) => {
            let done = crate::tr!(
                l,
                "{table} marked as date table",
                "{table} marquée comme table de dates",
                table
            );
            finished(app, &table, r, done);
        }
        Step::Unmark(table) => {
            let done = crate::tr!(
                l,
                "{table} is no longer marked as date table",
                "{table} n'est plus marquée comme table de dates",
                table
            );
            finished(app, &table, r, done);
        }
    }
}

/// The answer of Mark or Unmark of `table`: its dialog closes with `done` in the status bar, or
/// shows the error; the dialog the reader has since opened on another table stays as it is.
fn finished(app: &mut App, table: &str, r: Result<Value, String>, done: String) {
    let mut dialog = app.cmd.mark_date.as_mut().filter(|d| d.table == table);
    match r {
        Ok(_) => {
            if dialog.is_some() {
                app.cmd.mark_date = None;
            }
            app.status = done;
        }
        Err(e) => {
            let e = crate::app::clip(&e, 600);
            match dialog.as_mut() {
                Some(d) => {
                    d.running = false;
                    d.problem = Some(e);
                }
                None => app.error = Some(e),
            }
        }
    }
}

/// Draws the open dialog.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.mark_date.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    let mut mark = false;
    let mut unmark = false;
    let is_marked = marked(app, &d.table);
    let mut table = d.table.clone();
    egui::Window::new(l.t("Mark as date table", "Marquer comme table de dates"))
        .id(egui::Id::unique("bicraft-mark-date-table"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 440.0);
            widgets::dialog_body(ui, "bicraft-mark-date-body", |ui| {
                body(app, ui, &mut d, &mut table, l);
            });
            let why = match (&d.column, &d.values) {
                _ if d.running => l.t("Running…", "Exécution…"),
                (_, Values::Reading) => l.t("Checking the dates…", "Vérification des dates…"),
                (None, _) => l.t("No column qualifies", "Aucune colonne ne convient"),
                _ => "",
            };
            let primary = widgets::Primary {
                label: l.t("Mark", "Marquer"),
                enabled: why.is_empty(),
                why,
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |ui| {
                let why = if d.running {
                    l.t("Running…", "Exécution…")
                } else {
                    l.t(
                        "This table is not marked as date table",
                        "Cette table n'est pas marquée comme table de dates",
                    )
                };
                let r = ui
                    .add_enabled(
                        is_marked && !d.running,
                        egui::Button::new(l.t("Unmark", "Retirer la marque")),
                    )
                    .why_disabled(why);
                unmark = r.clicked();
            });
            mark = footer.ok();
            close |= footer.cancel.clicked();
        });
    close |= crate::keyboard::escape(ctx);
    if !open || close {
        return;
    }
    if table != d.table {
        read(app, table);
        return;
    }
    if unmark {
        d.problem = None;
        d.running = app.run(
            Call {
                id: COMMAND,
                params: json!({"name": d.table, "data_category": null}),
            },
            Then::MarkDate(Step::Unmark(d.table.clone())),
        );
    } else if mark && let Some(column) = &d.column {
        d.problem = None;
        d.running = app.run(
            Call {
                id: COMMAND,
                params: json!({"name": d.table, "data_category": "Time", "key_column": column}),
            },
            Then::MarkDate(Step::Mark(d.table.clone())),
        );
    }
    app.cmd.mark_date = Some(d);
}

fn body(app: &App, ui: &mut Ui, d: &mut Dialog, table: &mut String, l: Lang) {
    let t = Tokens::get(ui.ctx());
    ui.horizontal(|ui| {
        let r = ui.add_sized([110.0, 20.0], egui::Label::new(l.t("Table", "Table")));
        egui::ComboBox::from_id_salt("bicraft-mark-date-of")
            .selected_text(crate::app::clip(table, 40))
            .width(260.0)
            .show_ui(ui, |ui| {
                for n in table_names(app) {
                    let text = crate::app::clip(&n, 60);
                    ui.selectable_value(table, n, text);
                }
            })
            .response
            .labelled_by(r.id);
    });
    if marked(app, &d.table) {
        ui.label(
            RichText::new(l.t("Marked as date table.", "Marquée comme table de dates.")).color(t.text_dim),
        );
    }
    ui.add_space(6.0);
    ui.label(RichText::new(l.t("Date column", "Colonne de dates")).font(crate::theme::bold(13.0)));
    ui.label(
        RichText::new(l.t(
            "One row per day: no blank, no day twice, no day missing, always the same time.",
            "Une ligne par jour : aucune valeur vide, aucun jour en double ni manquant, toujours la même heure.",
        ))
        .color(t.text_dim),
    );
    ui.add_space(4.0);
    let cols = columns(app, &d.table);
    egui::ScrollArea::vertical()
        .id_salt("bicraft-mark-date-columns")
        .max_height(260.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            // the dates first: they are what is looked for
            for c in cols
                .iter()
                .filter(|c| c.date)
                .chain(cols.iter().filter(|c| !c.date))
            {
                let fault = fault(c, &d.values).map(|f| f.text(l));
                let on = d.column.as_ref() == Some(&c.name);
                let r = ui
                    .add_enabled(fault.is_none(), egui::RadioButton::new(on, c.name.as_str()))
                    .why(fault.is_none(), fault.unwrap_or_default());
                if r.clicked() {
                    d.column = Some(c.name.clone());
                }
                if let Some(why) = fault {
                    ui.indent(("bicraft-mark-date-why", &c.name), |ui| {
                        ui.label(RichText::new(why).small().color(t.text_dim));
                    });
                }
            }
        });
    if d.values == Values::Unread {
        ui.label(
            RichText::new(l.t(
                "No data to check the dates with.",
                "Aucune donnée pour vérifier les dates.",
            ))
            .color(t.text_dim),
        );
    }
    if let Some(p) = &d.problem {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("⚠ {p}")).color(t.err_text));
    }
}
