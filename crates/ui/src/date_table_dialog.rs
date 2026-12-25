//! Model › Calculations › New date table (G145): the dialog of `model.add_date_table`. Its
//! fields are the command's params: the name, DAX or Power Query, the bounds (from the model's
//! dates or typed), the fiscal year's first month, the week's first day or ISO weeks, the
//! culture of the names (the columns' own too, when asked), the column groups, the holidays (typed, one per line), the date-table
//! mark, the fact date columns to relate, and auto date/time. Create runs the command; its
//! answer is said through the status bar (the polite live region) and an error stays in the
//! dialog. The palette's entry opens the same dialog.
//!
//! Role: create table date (ui)

use egui::{RichText, Ui};
use serde_json::{Map, Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets;

pub const COMMAND: &str = "model.add_date_table";
/// Most date columns the dialog lists to relate.
const MAX_LISTED: usize = 500;
/// Most holiday lines read.
const MAX_HOLIDAYS: usize = 1_000;

/// The column groups, with their labels.
const GROUPS: [(&str, &str, &str); 8] = [
    ("year", "Year", "Année"),
    ("quarter", "Quarter", "Trimestre"),
    ("month", "Month number and name", "Numéro et nom du mois"),
    ("month_year", "Month and year", "Mois et année"),
    ("week", "Week of the year", "Semaine de l'année"),
    ("day_of_week", "Day of the week", "Jour de la semaine"),
    (
        "fiscal",
        "Fiscal year, quarter and month",
        "Année, trimestre et mois fiscaux",
    ),
    ("holidays", "Holidays", "Jours fériés"),
];

/// Days of the week, Sunday first, with their labels (the command's values).
const DAYS: [(&str, &str, &str); 7] = [
    ("sunday", "Sunday", "Dimanche"),
    ("monday", "Monday", "Lundi"),
    ("tuesday", "Tuesday", "Mardi"),
    ("wednesday", "Wednesday", "Mercredi"),
    ("thursday", "Thursday", "Jeudi"),
    ("friday", "Friday", "Vendredi"),
    ("saturday", "Saturday", "Samedi"),
];

const MONTHS: [(&str, &str); 12] = [
    ("January", "Janvier"),
    ("February", "Février"),
    ("March", "Mars"),
    ("April", "Avril"),
    ("May", "Mai"),
    ("June", "Juin"),
    ("July", "Juillet"),
    ("August", "Août"),
    ("September", "Septembre"),
    ("October", "Octobre"),
    ("November", "Novembre"),
    ("December", "Décembre"),
];

/// The open dialog's values.
#[derive(Debug, Clone, PartialEq)]
pub struct Dialog {
    pub name: String,
    /// `dax` or `m`.
    pub source: &'static str,
    /// Bounds from the model's dates (else `start` and `end`).
    pub auto: bool,
    pub start: String,
    pub end: String,
    /// 1 to 12.
    pub fiscal_month: u8,
    /// `None`: the culture's first day.
    pub first_day: Option<usize>,
    pub iso: bool,
    /// Empty: the model's culture.
    pub culture: String,
    /// The columns named in the culture's language too.
    pub localized: bool,
    /// One flag per [`GROUPS`] entry.
    pub groups: [bool; 8],
    /// One holiday per line: `YYYY-MM-DD Name`.
    pub holidays: String,
    pub mark: bool,
    /// The fact date columns ticked (`'T'[C]`).
    pub relate: Vec<String>,
    pub disable_auto_date: bool,
    /// Why Create is refused, or the command's error.
    pub problem: Option<String>,
}

impl Default for Dialog {
    fn default() -> Self {
        Dialog {
            name: "Date".into(),
            source: "dax",
            auto: true,
            start: String::new(),
            end: String::new(),
            fiscal_month: 1,
            first_day: None,
            iso: false,
            culture: String::new(),
            localized: false,
            groups: [true, true, true, true, true, true, false, false],
            holidays: String::new(),
            mark: true,
            relate: Vec::new(),
            disable_auto_date: false,
            problem: None,
        }
    }
}

fn name_of(v: &Value) -> String {
    v.get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// A column reference as the command reads it: `'Sales'[Order Date]`.
fn column_ref(t: &str, c: &str) -> String {
    format!("'{}'[{}]", t.replace('\'', "''"), c.replace(']', "]]"))
}

/// The model's date columns: (reference, label).
fn date_columns(app: &App) -> Vec<(String, String)> {
    date_column_names(app)
        .into_iter()
        .map(|(t, c)| (column_ref(&t, &c), format!("{t}[{c}]")))
        .collect()
}

/// The model's date columns: (table, column).
fn date_column_names(app: &App) -> Vec<(String, String)> {
    let tables = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for t in &tables {
        let tn = name_of(t);
        if tn.starts_with("LocalDateTable_") || tn.starts_with("DateTableTemplate_") {
            continue;
        }
        for c in t.get("columns").and_then(Value::as_array).into_iter().flatten() {
            if c.get("data_type").and_then(Value::as_str) == Some("dateTime") {
                out.push((tn.clone(), name_of(c)));
            }
        }
        if out.len() >= MAX_LISTED {
            break;
        }
    }
    out.truncate(MAX_LISTED);
    out
}

/// `Date`, else `Date 2`, `Date 3`… the first name no table has.
fn free_name(app: &App) -> String {
    let taken: Vec<String> = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|t| name_of(t).to_lowercase()).collect())
        .unwrap_or_default();
    let free = |n: &str| !taken.contains(&n.to_lowercase());
    if free("Date") {
        return "Date".into();
    }
    (2..1000)
        .map(|i| format!("Date {i}"))
        .find(|n| free(n))
        .unwrap_or_else(|| "Date".into())
}

/// The date columns ticked when the dialog opens: the first one of each table that a
/// relationship can start from, so that the new table filters the model as it is made. Left to
/// the user: a table on the one side of a relationship (a second path to the tables it filters)
/// and one whose dates a date table filters already.
fn suggested(app: &App) -> Vec<String> {
    let rels = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/relationships"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let s = |r: &Value, k: &str| {
        r.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_lowercase()
    };
    let own: Vec<&Value> = rels
        .iter()
        .filter(|r| !s(r, "to_table").starts_with("localdatetable_"))
        .collect();
    let mut seen: Vec<String> = Vec::new();
    let mut out = Vec::new();
    for (table, column) in date_column_names(app) {
        let t = table.to_lowercase();
        if seen.contains(&t) {
            continue;
        }
        seen.push(t.clone());
        let filters = own.iter().any(|r| s(r, "to_table") == t);
        let dated = own
            .iter()
            .any(|r| s(r, "from_table") == t && s(r, "from_column") == column.to_lowercase());
        if !filters && !dated {
            out.push(column_ref(&table, &column));
        }
    }
    out
}

/// Opens the dialog.
pub fn open(app: &mut App) {
    app.cmd.date_table = Some(Dialog {
        name: free_name(app),
        relate: suggested(app),
        ..Dialog::default()
    });
}

/// The button (or the palette) runs the command without params: the dialog opens instead.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    if id != COMMAND || params.as_object().is_some_and(|o| !o.is_empty()) {
        return false;
    }
    open(app);
    true
}

/// The holidays typed, one per line (`YYYY-MM-DD Name`), or the first bad line.
fn holidays(text: &str, l: Lang) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let (date, name) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        if name.trim().is_empty() {
            return Err(crate::tr!(
                l,
                "Holidays, line {i}: write the date (YYYY-MM-DD), a space, then the name.",
                "Jours fériés, ligne {i} : écrivez la date (AAAA-MM-JJ), une espace, puis le nom.",
                i = i + 1
            ));
        }
        out.push(json!({"date": date, "name": name.trim()}));
        if out.len() > MAX_HOLIDAYS {
            return Err(l
                .t("At most 1,000 holidays.", "Au plus 1 000 jours fériés.")
                .into());
        }
    }
    Ok(out)
}

/// The command and its params the dialog's values give, or what is wrong with them.
pub fn call(d: &Dialog, l: Lang) -> Result<Call, String> {
    let name = d.name.trim();
    if name.is_empty() {
        return Err(l.t("Type a name.", "Saisissez un nom.").into());
    }
    let mut p = Map::new();
    p.insert("name".into(), json!(name));
    p.insert("source".into(), json!(d.source));
    if d.auto {
        p.insert("auto".into(), json!(true));
    } else {
        if d.start.trim().is_empty() || d.end.trim().is_empty() {
            return Err(l
                .t(
                    "Type the first and last days (YYYY-MM-DD), or take them from the model's dates.",
                    "Saisissez le premier et le dernier jour (AAAA-MM-JJ), ou prenez-les dans les dates du modèle.",
                )
                .into());
        }
        p.insert("start".into(), json!(d.start.trim()));
        p.insert("end".into(), json!(d.end.trim()));
    }
    let hol = holidays(&d.holidays, l)?;
    let mut groups: Vec<&str> = GROUPS
        .iter()
        .zip(d.groups)
        .filter(|(_, on)| *on)
        .map(|(g, _)| g.0)
        .collect();
    if hol.is_empty() {
        groups.retain(|g| *g != "holidays");
    } else if !groups.contains(&"holidays") {
        groups.push("holidays");
    }
    p.insert("columns".into(), json!(groups));
    if !hol.is_empty() {
        p.insert("holidays".into(), Value::Array(hol));
    }
    p.insert(
        "fiscal_year_start_month".into(),
        json!(d.fiscal_month.clamp(1, 12)),
    );
    if d.iso {
        p.insert("iso_weeks".into(), json!(true));
    } else if let Some(day) = d.first_day.and_then(|i| DAYS.get(i)) {
        p.insert("first_day_of_week".into(), json!(day.0));
    }
    if !d.culture.trim().is_empty() {
        p.insert("culture".into(), json!(d.culture.trim()));
    }
    if d.localized {
        p.insert("localized_names".into(), json!(true));
    }
    p.insert("mark_as_date_table".into(), json!(d.mark));
    if !d.relate.is_empty() {
        p.insert("relate_to".into(), json!(d.relate));
    }
    p.insert("disable_auto_date".into(), json!(d.disable_auto_date));
    Ok(Call {
        id: COMMAND,
        params: Value::Object(p),
    })
}

/// The command's answer: the status bar (a polite live region) says what was made and the
/// dialog closes; an error stays in the dialog and is said too.
pub fn answer(app: &mut App, r: Result<Value, String>) {
    let l = app.lang;
    match r {
        Ok(v) => {
            let n = |k: &str| v.get(k).and_then(Value::as_array).map_or(0, Vec::len);
            let rows = v.get("rows").and_then(Value::as_u64).unwrap_or(0);
            app.status = crate::tr!(
                l,
                "Date table created {table}: {rows} days, {columns} columns, {relationships} relationships",
                "Table de dates créée {table} : {rows} jours, {columns} colonnes, {relationships} relations",
                table = v.get("table").and_then(Value::as_str).unwrap_or_default(),
                rows,
                columns = n("columns"),
                relationships = n("relationships")
            );
            app.cmd.date_table = None;
        }
        Err(e) => {
            let e = crate::app::clip(&e, 600);
            app.status = crate::tr!(
                l,
                "Date table not created: {error}",
                "Table de dates non créée : {error}",
                error = e
            );
            match app.cmd.date_table.as_mut() {
                Some(d) => d.problem = Some(e),
                None => app.error = Some(e),
            }
        }
    }
}

/// Draws the open dialog.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.date_table.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    egui::Window::new(l.t("New date table", "Nouvelle table de dates"))
        .id(egui::Id::unique("bicraft-new-date-table"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 520.0);
            widgets::dialog_body(ui, "bicraft-date-table-body", |ui| body(app, ui, &mut d, l));
            footer(app, ui, &mut d, l, &mut close);
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    app.cmd.date_table = (open && !close).then_some(d);
}

fn labelled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui, egui::Id)) {
    ui.horizontal(|ui| {
        let r = ui.add_sized([170.0, 20.0], egui::Label::new(label));
        add(ui, r.id);
    });
}

fn text_field(ui: &mut Ui, label: &str, value: &mut String, hint: &str) {
    labelled(ui, label, |ui, label_id| {
        ui.add(
            crate::text_box::TextEdit::singleline(value)
                .char_limit(256)
                .hint_text(hint)
                .desired_width(220.0),
        )
        .labelled_by(label_id);
    });
}

fn combo<T: PartialEq + Copy>(ui: &mut Ui, label: &str, salt: &str, value: &mut T, choices: &[(T, String)]) {
    labelled(ui, label, |ui, label_id| {
        let current = choices
            .iter()
            .find(|c| c.0 == *value)
            .map(|c| c.1.clone())
            .unwrap_or_default();
        egui::ComboBox::from_id_salt(salt)
            .selected_text(current)
            .width(220.0)
            .show_ui(ui, |ui| {
                for (k, text) in choices {
                    ui.selectable_value(value, *k, text);
                }
            })
            .response
            .labelled_by(label_id);
    });
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).font(crate::theme::bold(13.0)));
}

/// Why the last Create was refused, then Create and Cancel.
fn footer(app: &mut App, ui: &mut Ui, d: &mut Dialog, l: Lang, close: &mut bool) {
    if let Some(p) = &d.problem {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("⚠ {p}")).color(Tokens::get(ui.ctx()).err_text));
    }
    let create = widgets::Primary {
        label: l.t("Create", "Créer"),
        enabled: true,
        why: "",
    };
    let footer = widgets::dialog_footer(ui, Some(create), l.t("Cancel", "Annuler"), |_| {});
    if footer.ok() {
        match call(d, l) {
            Ok(c) => {
                d.problem = None;
                app.run(c, Then::DateTable);
            }
            Err(e) => d.problem = Some(e),
        }
    }
    *close |= footer.cancel.clicked();
}

fn body(app: &mut App, ui: &mut Ui, d: &mut Dialog, l: Lang) {
    let t = Tokens::of(app.prefs.theme);
    ui.label(
        RichText::new(l.t(
            "A table with one row per day, marked as the model's date table.",
            "Une table d'une ligne par jour, marquée comme table de dates du modèle.",
        ))
        .color(t.text_dim),
    );
    ui.add_space(4.0);
    text_field(ui, l.t("Name", "Nom"), &mut d.name, "");
    combo(
        ui,
        l.t("Built with", "Construite avec"),
        "bicraft-date-table-source",
        &mut d.source,
        &[
            (
                "dax",
                l.t("DAX (calculated table)", "DAX (table calculée)").to_string(),
            ),
            (
                "m",
                l.t("Power Query (M query)", "Power Query (requête M)")
                    .to_string(),
            ),
        ],
    );
    heading(ui, l.t("Days", "Jours"));
    ui.checkbox(
        &mut d.auto,
        l.t(
            "From the model's dates, whole years",
            "D'après les dates du modèle, années entières",
        ),
    );
    if !d.auto {
        text_field(ui, l.t("First day", "Premier jour"), &mut d.start, "2024-01-01");
        text_field(ui, l.t("Last day", "Dernier jour"), &mut d.end, "2025-12-31");
    }
    heading(ui, l.t("Calendar", "Calendrier"));
    let months: Vec<(u8, String)> = MONTHS
        .iter()
        .enumerate()
        .map(|(i, m)| (u8::try_from(i + 1).unwrap_or(1), l.t(m.0, m.1).to_string()))
        .collect();
    combo(
        ui,
        l.t("Fiscal year starts in", "L'année fiscale commence en"),
        "bicraft-date-table-fiscal",
        &mut d.fiscal_month,
        &months,
    );
    ui.checkbox(
        &mut d.iso,
        l.t("ISO weeks (from Monday)", "Semaines ISO (à partir du lundi)"),
    );
    if !d.iso {
        let mut days: Vec<(Option<usize>, String)> =
            vec![(None, l.t("The culture's", "Celui de la culture").to_string())];
        days.extend(
            DAYS.iter()
                .enumerate()
                .map(|(i, x)| (Some(i), l.t(x.1, x.2).to_string())),
        );
        combo(
            ui,
            l.t("Weeks start on", "Les semaines commencent le"),
            "bicraft-date-table-first-day",
            &mut d.first_day,
            &days,
        );
    }
    text_field(
        ui,
        l.t("Culture of the names", "Culture des noms"),
        &mut d.culture,
        l.t("the model's", "celle du modèle"),
    );
    ui.checkbox(
        &mut d.localized,
        l.t(
            "Name the columns in that culture's language",
            "Nommer les colonnes dans la langue de cette culture",
        ),
    );
    heading(ui, l.t("Columns", "Colonnes"));
    for (i, g) in GROUPS.iter().enumerate().take(7) {
        if let Some(on) = d.groups.get_mut(i) {
            ui.checkbox(on, l.t(g.1, g.2));
        }
    }
    heading(ui, l.t("Holidays", "Jours fériés"));
    let hint = l.t(
        "One per line: 2025-12-25 Christmas",
        "Un par ligne : 2025-12-25 Noël",
    );
    let r = ui.label(hint);
    ui.add(
        crate::text_box::TextEdit::multiline(&mut d.holidays)
            .char_limit(64 * 1024)
            .desired_rows(3)
            .desired_width(480.0),
    )
    .labelled_by(r.id);
    heading(ui, l.t("Model", "Modèle"));
    ui.checkbox(
        &mut d.mark,
        l.t("Mark as date table", "Marquer comme table de dates"),
    );
    ui.checkbox(
        &mut d.disable_auto_date,
        l.t(
            "Turn off auto date/time for this file",
            "Désactiver la date/heure automatique pour ce fichier",
        ),
    );
    let cols = date_columns(app);
    if !cols.is_empty() {
        ui.label(l.t(
            "Relate these date columns (many to one, single direction):",
            "Relier ces colonnes de dates (plusieurs à un, direction unique) :",
        ));
        egui::ScrollArea::vertical()
            .id_salt("bicraft-date-table-relate")
            .max_height(140.0)
            .show(ui, |ui| {
                for (r, label) in &cols {
                    let mut on = d.relate.contains(r);
                    if ui.checkbox(&mut on, label).changed() {
                        if on {
                            d.relate.push(r.clone());
                        } else {
                            d.relate.retain(|x| x != r);
                        }
                    }
                }
            });
    }
}
