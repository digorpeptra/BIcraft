//! The Measure tab's controls for the measure selected in the Model view, as the Data view's
//! Column tools: its name, its home table and its format, each a command run when it changes.
//!
//! Role: edit measure (ui)

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::actions::Call;
use crate::app::{App, Then};
use crate::data_view::{FORMATS, picker};
use crate::model_view::Sel;
use crate::ribbon;
use crate::theme;
use crate::widgets::{self, Why};

/// The selected measure: its table, its name and its entry in the snapshot.
fn selected(app: &App) -> Option<(String, String, Value)> {
    let Some(Sel::Measure { table, name }) = &app.model_view.sel else {
        return None;
    };
    let list = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let named = |v: &Value, n: &str| v.get("name").and_then(Value::as_str) == Some(n);
    let model = app.loaded.as_ref()?.snap.get("model")?.clone();
    let t = list(&model, "tables").into_iter().find(|t| named(t, table))?;
    let m = list(&t, "measures").into_iter().find(|m| named(m, name))?;
    Some((table.clone(), name.clone(), m))
}

fn send(app: &mut App, id: &'static str, params: Value) -> bool {
    app.run(Call { id, params }, Then::Nothing)
}

/// The measure's name (Enter renames it, in the report too) and its home table.
pub fn name_and_table(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let Some((table, name, _)) = selected(app) else {
        return;
    };
    let can_rename = ribbon::state(app, "measure.rename");
    let rename = can_rename.is_ok();
    let can_move = ribbon::state(app, "measure.move");
    let tables: Vec<String> = app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let (mut new_name, mut to) = (None, None);
    widgets::rows(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(l.t("Name", "Nom")).font(theme::font(11.5)));
            let id = egui::Id::unique("bicraft-measure-name");
            let kept = ui.data(|d| d.get_temp::<(String, String)>(id));
            let mut text = kept
                .filter(|(of, _)| *of == name)
                .map_or_else(|| name.clone(), |(_, text)| text);
            let r = ui.add_enabled(
                rename,
                crate::text_box::TextEdit::singleline(&mut text).desired_width(150.0),
            );
            r.widget_info(|| {
                let label = l.t("Measure name", "Nom de la mesure");
                egui::WidgetInfo::labeled(egui::Role::TextInput, rename, label)
            });
            let r = r.why_state(l, &can_rename);
            let wanted = text.trim().to_string();
            if r.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                && !wanted.is_empty()
                && wanted != name
            {
                new_name = Some(wanted);
            }
            ui.data_mut(|d| d.insert_temp(id, (name.clone(), text)));
        });
        ui.add_space(4.0);
        let list: Vec<(&str, &str, &str)> = tables
            .iter()
            .map(|t| (t.as_str(), t.as_str(), t.as_str()))
            .collect();
        let label = l.t("Home table", "Table d'accueil");
        to = picker(ui, "home-table", label, &table, &list, &can_move, l);
    });
    if let Some(n) = new_name {
        let p = json!({"table": table, "name": name, "new_name": n, "update_report": true});
        if send(app, "measure.rename", p) {
            app.model_view.select(Some(Sel::Measure { table, name: n }));
        }
    } else if let Some(to) = to {
        let p = json!({"name": name, "to_table": to, "update_report": true});
        if send(app, "measure.move", p) {
            app.model_view.select(Some(Sel::Measure { table: to, name }));
        }
    }
}

/// The measure's format.
pub fn format(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let Some((table, name, m)) = selected(app) else {
        return;
    };
    let can = ribbon::state(app, "measure.set");
    let now = m.get("format_string").and_then(Value::as_str).unwrap_or("");
    let mut set = None;
    widgets::rows(ui, |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.add_space(6.0);
        let label = l.t("Format", "Format");
        set = picker(ui, "measure-format", label, now, FORMATS, &can, l);
    });
    if let Some(f) = set {
        let f = if f.is_empty() { Value::Null } else { json!(f) };
        send(
            app,
            "measure.set",
            json!({"table": table, "name": name, "format_string": f}),
        );
    }
}
