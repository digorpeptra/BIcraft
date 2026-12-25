//! Home › Transform data › Edit parameters (Power BI Desktop's dialog of the same name): the
//! dialog lists the model's Power Query parameters (`parameter.list`) with their current value,
//! each in a box labelled with its name (a list of allowed values is a drop-down, true/false too);
//! OK runs `parameter.set` with the values changed (one undo step), whose engine checks the types
//! and the allowed values; a refusal stays in the dialog. The tables load the new values at their
//! next refresh.
//! Role: edit parameter (ui)

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets::{self, Why};

pub const LIST: &str = "parameter.list";
pub const SET: &str = "parameter.set";
/// The commands the dialog runs (the coverage test reads it).
pub const COMMANDS: &[&str] = &[LIST, SET];
/// Most parameters listed.
const MAX_LISTED: usize = 500;

/// One parameter of the list.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: String,
    /// `Text`, `Number`, `Logical`, `Date`, …
    pub ty: String,
    /// The value as typed in the box.
    pub text: String,
    /// The value as listed (an unchanged box is not sent).
    pub was: String,
    /// The allowed values as listed (`None`: any value); the one picked is sent as it is.
    pub allowed: Option<Vec<Value>>,
    /// The listed value was a number (an Any parameter keeps a number a number).
    pub number: bool,
    /// A type `parameter.set` writes.
    pub editable: bool,
    pub description: Option<String>,
}

/// The dialog while it is open.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dialog {
    /// `None` while the list is read.
    pub rows: Option<Vec<Row>>,
    pub error: Option<String>,
}

/// A listed value as the box shows it.
fn shown(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Edit parameters (the menu item, the palette's entry) opens the dialog; a call with its
/// `values` runs as it is.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    if id != SET || params.get("values").is_some() {
        return false;
    }
    open(app);
    true
}

/// Opens the dialog and reads the parameters.
pub fn open(app: &mut App) {
    app.cmd.param_edit = Some(Dialog::default());
    app.run(
        Call {
            id: LIST,
            params: json!({}),
        },
        Then::ParamEdit,
    );
}

/// The answer of the list (fills the dialog) or of OK (closes it).
pub fn answer(app: &mut App, r: Result<Value, String>) {
    let l = app.lang;
    let v = match r {
        Ok(v) => v,
        Err(e) => {
            match app.cmd.param_edit.as_mut() {
                Some(d) => {
                    d.error = Some(clip(&e, 600));
                    if d.rows.is_none() {
                        d.rows = Some(Vec::new());
                    }
                }
                None => app.error = Some(e),
            }
            return;
        }
    };
    if let Some(list) = v.get("parameters").filter(|_| v.get("dry_run").is_some()) {
        let n = list.as_array().map_or(0, Vec::len);
        app.status = crate::trn!(
            l,
            n,
            [
                "{n} parameter changed: refresh to load the tables with it",
                "{n} parameters changed: refresh to load the tables with them"
            ],
            [
                "{n} paramètre modifié : actualisez pour charger les tables avec lui",
                "{n} paramètres modifiés : actualisez pour charger les tables avec eux"
            ]
        );
        app.cmd.param_edit = None;
        return;
    }
    let Some(d) = app.cmd.param_edit.as_mut() else {
        return;
    };
    let text = |p: &Value, k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    d.rows = Some(
        v.get("parameters")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_LISTED)
            .map(|p| {
                let editable = p.get("editable").and_then(Value::as_bool).unwrap_or(false);
                let value = p.get("value").map(shown).unwrap_or_default();
                // a value written otherwise (a duration…) shows its M text, read-only
                let value = if value.is_empty() && !editable {
                    text(p, "m")
                } else {
                    value
                };
                Row {
                    name: text(p, "name"),
                    ty: text(p, "type"),
                    text: value.clone(),
                    was: value,
                    allowed: p
                        .get("allowed")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().take(MAX_LISTED).cloned().collect()),
                    number: p.get("value").is_some_and(Value::is_number),
                    editable,
                    description: p
                        .get("description")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                }
            })
            .collect(),
    );
}

/// A typed value of `row` as `parameter.set` takes it, or why the text is not one.
fn value_of(row: &Row, l: Lang) -> Result<Value, String> {
    if let Some(v) = row.allowed.iter().flatten().find(|v| shown(v) == row.text) {
        return Ok(v.clone());
    }
    let t = row.text.trim();
    let number = || {
        t.replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
    };
    match row.ty.to_ascii_lowercase().as_str() {
        "number" => number().ok_or_else(|| {
            crate::tr!(
                l,
                "{name}: a number is needed",
                "{name} : un nombre est attendu",
                name = row.name
            )
        }),
        "logical" => match t.to_ascii_lowercase().as_str() {
            "true" => Ok(json!(true)),
            "false" => Ok(json!(false)),
            _ => Err(crate::tr!(
                l,
                "{name}: true or false",
                "{name} : true ou false",
                name = row.name
            )),
        },
        // an Any parameter that held a number keeps one
        "any" if row.number => Ok(number().unwrap_or_else(|| json!(row.text))),
        _ => Ok(json!(row.text)),
    }
}

/// The `parameter.set` call of the boxes changed (`Ok(None)`: nothing changed), or the first
/// value that is not one.
pub fn call(d: &Dialog, l: Lang) -> Result<Option<Call>, String> {
    let mut values = serde_json::Map::new();
    for r in d.rows.iter().flatten().filter(|r| r.editable && r.text != r.was) {
        values.insert(r.name.clone(), value_of(r, l)?);
    }
    Ok((!values.is_empty()).then(|| Call {
        id: SET,
        params: json!({"values": values}),
    }))
}

/// Draws the dialog when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.param_edit.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    let mut go = None;
    egui::Window::new(l.t("Edit parameters", "Modifier les paramètres"))
        .id(egui::Id::unique("bicraft-param-edit"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 460.0);
            widgets::dialog_body(ui, "bicraft-param-edit-list", |ui| body(ui, &mut d, l));
            go = footer(ui, &mut d, l, &mut close);
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    let keep = open && !close;
    app.cmd.param_edit = keep.then_some(d);
    if let Some(c) = go {
        app.run(c, Then::ParamEdit);
    }
}

fn body(ui: &mut Ui, d: &mut Dialog, l: Lang) {
    let t = Tokens::get(ui.ctx());
    let Some(rows) = d.rows.as_mut() else {
        ui.label(l.t("Reading the parameters…", "Lecture des paramètres…"));
        return;
    };
    if rows.is_empty() && d.error.is_none() {
        ui.label(l.t(
            "The model has no parameters. Manage parameters in Transform data adds one.",
            "Le modèle n'a pas de paramètre. Gérer les paramètres dans Transformer les données en ajoute un.",
        ));
    }
    for (i, r) in rows.iter_mut().enumerate() {
        ui.label(RichText::new(&r.name).strong());
        let mut detail = type_name(&r.ty, l).to_string();
        if let Some(desc) = &r.description {
            detail.push_str(" · ");
            detail.push_str(&clip(desc, 120));
        }
        if !r.editable {
            detail.push_str(l.t(
                " · this type is edited in Transform data",
                " · ce type se modifie dans Transformer les données",
            ));
        }
        ui.label(RichText::new(detail).color(t.text_dim).small());
        let name = r.name.clone();
        let choices: Option<Vec<String>> = match (&r.allowed, r.ty.eq_ignore_ascii_case("logical")) {
            (Some(a), _) => Some(a.iter().map(shown).collect()),
            (None, true) => Some(vec!["true".into(), "false".into()]),
            (None, false) => None,
        };
        match choices {
            Some(list) if r.editable => {
                let resp = egui::ComboBox::from_id_salt(("bicraft-param-edit-choice", i))
                    .selected_text(clip(&r.text, 60))
                    .width(300.0)
                    .show_ui(ui, |ui| {
                        for c in &list {
                            ui.selectable_value(&mut r.text, c.clone(), clip(c, 60));
                        }
                    });
                resp.response
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
            }
            _ => {
                let resp = ui.add_enabled(
                    r.editable,
                    crate::text_box::TextEdit::singleline(&mut r.text)
                        .char_limit(4000)
                        .desired_width(300.0),
                );
                let editable = r.editable;
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, editable, &name));
                resp.why(
                    editable,
                    l.t(
                        "Computed by its query: change it in the Power Query editor.",
                        "Calculé par sa requête : modifiez-le dans l'éditeur Power Query.",
                    ),
                );
            }
        }
        ui.add_space(6.0);
    }
}

/// The value's problem or the command's error, then OK and Cancel; only Close when there is no
/// parameter to change. The call of an OK.
fn footer(ui: &mut Ui, d: &mut Dialog, l: Lang, close: &mut bool) -> Option<Call> {
    let t = Tokens::get(ui.ctx());
    let planned = call(d, l);
    if let Some(e) = d.error.as_ref().or(planned.as_ref().err()) {
        ui.label(RichText::new(format!("⚠ {}", clip(e, 600))).color(t.warn));
    }
    let listed = d.rows.as_ref().is_some_and(|r| !r.is_empty());
    let primary = listed.then(|| widgets::Primary {
        label: l.t("OK", "OK"),
        enabled: planned.is_ok(),
        why: l.t("Correct the value first", "Corrigez d'abord la valeur"),
    });
    let cancel = if listed {
        l.t("Cancel", "Annuler")
    } else {
        l.t("Close", "Fermer")
    };
    let footer = widgets::dialog_footer(ui, primary, cancel, |_| {});
    let mut go = None;
    if footer.ok() {
        match planned {
            Ok(Some(c)) => {
                d.error = None;
                go = Some(c);
            }
            // nothing changed: OK closes
            Ok(None) => *close = true,
            Err(_) => {}
        }
    }
    *close |= footer.cancel.clicked();
    go
}

/// The type of a parameter as the reader names it (its code when it has no name here).
fn type_name(ty: &str, l: Lang) -> &str {
    match ty.to_ascii_lowercase().as_str() {
        "text" => l.t("Text", "Texte"),
        "number" => l.t("Number", "Nombre"),
        "logical" => l.t("True/False", "Vrai/Faux"),
        "date" => l.t("Date", "Date"),
        "datetime" => l.t("Date/Time", "Date/Heure"),
        "time" => l.t("Time", "Heure"),
        "duration" => l.t("Duration", "Durée"),
        "any" => l.t("Any", "Quelconque"),
        _ => ty,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(ty: &str, was: &str, text: &str) -> Row {
        Row {
            name: "P".into(),
            ty: ty.into(),
            text: text.into(),
            was: was.into(),
            allowed: None,
            number: false,
            editable: true,
            description: None,
        }
    }

    #[test]
    fn only_changed_boxes_are_sent_with_their_type() {
        let l = Lang::En;
        let mut a = row("Number", "2025", "2026,5");
        a.name = "Year".into();
        let mut b = row("Text", "North", "North");
        b.name = "Region".into();
        let mut c = row("Logical", "true", "false");
        c.name = "Live".into();
        let d = Dialog {
            rows: Some(vec![a, b, c]),
            error: None,
        };
        let call = call(&d, l).unwrap().unwrap();
        assert_eq!(call.params, json!({"values": {"Year": 2026.5, "Live": false}}));
        let same = Dialog {
            rows: Some(vec![row("Text", "x", "x")]),
            error: None,
        };
        assert!(super::call(&same, l).unwrap().is_none());
        let bad = Dialog {
            rows: Some(vec![row("Number", "1", "one")]),
            error: None,
        };
        assert!(super::call(&bad, l).is_err());
        // an allowed value is sent as listed: a number stays a number, whatever the type says
        let mut pick = row("Any", "2025", "2026");
        pick.allowed = Some(vec![json!(2025), json!(2026)]);
        let one = Dialog {
            rows: Some(vec![pick]),
            error: None,
        };
        assert_eq!(
            super::call(&one, l).unwrap().unwrap().params,
            json!({"values": {"P": 2026}})
        );
    }
}
