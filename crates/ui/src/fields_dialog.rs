//! Choose the fields (docs/dev/templates.md "Take a visual"): what a visual shows, each field with
//! another of this report's model to show in its place. It opens by itself after a paste whose
//! visuals name fields the model does not have (a visual taken from another report, from the
//! Inspiration report first), with the fields of the same name already chosen, and from the
//! visual's menu (Replace fields). OK runs `visual.replace_fields`, which keeps the look; the
//! engine checks the choices (its error goes to the error bar).
//!
//! Role: edit field visual (ui)

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets;

pub const REPLACE: &str = "visual.replace_fields";
/// Most fields of the model the lists offer.
const MAX_LISTED: usize = 2000;
/// Most fields of the visuals the dialog lists.
const MAX_ROWS: usize = 100;

/// What takes the place of a field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum To {
    /// It stays as it is.
    Same,
    /// This field of the model (`Sales[Region]`, `[Total]`).
    Field(String),
    /// Nothing: the visual no longer shows it.
    Out,
}

/// A field the visuals show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// As the engine writes it.
    pub field: String,
    /// It groups the data: only a column can take its place.
    pub groups: bool,
    /// `date`, `text`, `number` or `boolean`, when it is known.
    pub data_type: Option<String>,
    /// The model does not have it.
    pub missing: bool,
    pub to: To,
}

/// The open dialog's values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldsDialog {
    pub page: String,
    pub visuals: Vec<String>,
    pub rows: Vec<Row>,
}

fn text_of(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// A column's type as the engine names it for a clip.
fn family(data_type: &str) -> &'static str {
    match data_type {
        "dateTime" | "date" => "date",
        "int64" | "double" | "decimal" | "number" => "number",
        "boolean" => "boolean",
        _ => "text",
    }
}

/// A field of the model: how commands write it, its table, its name, the family of its type
/// (`None`: a measure).
struct Offered {
    text: String,
    table: String,
    name: String,
    family: Option<&'static str>,
}

fn offered(app: &App) -> Vec<Offered> {
    let tables = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array);
    let mut out = Vec::new();
    for t in tables.into_iter().flatten() {
        let Some(table) = text_of(t, "name") else { continue };
        let of = |k: &str| t.get(k).and_then(Value::as_array).into_iter().flatten();
        let bracket = |n: &str| format!("[{}]", n.replace(']', "]]"));
        for m in of("measures").filter_map(|m| text_of(m, "name")) {
            out.push(Offered {
                text: bracket(&m),
                table: table.clone(),
                name: m,
                family: None,
            });
        }
        for c in of("columns") {
            let Some(name) = text_of(c, "name") else { continue };
            out.push(Offered {
                text: format!("'{}'{}", table.replace('\'', "''"), bracket(&name)),
                table: table.clone(),
                name,
                family: Some(family(c.get("data_type").and_then(Value::as_str).unwrap_or(""))),
            });
        }
        if out.len() >= MAX_LISTED {
            break;
        }
    }
    out.truncate(MAX_LISTED);
    out
}

/// The fields that can stand for `r`, the likeliest first: for a column that groups, those of
/// its type; for a value, the measures.
fn choices<'a>(r: &Row, all: &'a [Offered]) -> Vec<&'a Offered> {
    let mut out: Vec<&Offered> = all.iter().filter(|o| !r.groups || o.family.is_some()).collect();
    out.sort_by_key(|o| match (&r.data_type, o.family) {
        _ if !r.groups => usize::from(o.family.is_some()),
        (Some(t), Some(f)) => usize::from(t != f),
        _ => 0,
    });
    out
}

/// After a paste: the dialog for the fields it answers `missing`, if any.
pub fn after_paste(app: &mut App, v: &Value) {
    let rows: Vec<Row> = v
        .get("missing")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_ROWS)
        .filter_map(|m| {
            Some(Row {
                field: text_of(m, "field")?,
                groups: text_of(m, "kind").as_deref() == Some("column"),
                data_type: text_of(m, "type"),
                missing: true,
                to: text_of(m, "suggestion").map_or(To::Same, To::Field),
            })
        })
        .collect();
    let visuals: Vec<String> = v
        .get("visuals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str().map(str::to_string))
        .collect();
    let Some(page) = text_of(v, "page").filter(|_| !rows.is_empty() && !visuals.is_empty()) else {
        return;
    };
    app.cmd.fields = Some(FieldsDialog { page, visuals, rows });
}

/// Opens the dialog on the fields of one visual, as the snapshot gives them.
fn open(app: &mut App, page: &str, visual: &str) {
    let named = |v: &&Value, n: &str| v.get("name").and_then(Value::as_str) == Some(n);
    let list = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let fields = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report"))
        .map(|r| list(r, "pages"))
        .and_then(|p| p.iter().find(|p| named(p, page)).map(|p| list(p, "visuals")))
        .and_then(|v| v.iter().find(|v| named(v, visual)).map(|v| list(v, "fields")))
        .unwrap_or_default();
    let all = offered(app);
    let mut rows: Vec<Row> = Vec::new();
    for f in fields.iter().take(MAX_ROWS) {
        let (Some(field), Some(kind)) = (text_of(f, "text"), text_of(f, "kind")) else {
            continue;
        };
        if !["column", "measure", "aggregation"].contains(&kind.as_str())
            || rows.iter().any(|r| r.field == field)
        {
            continue;
        }
        let plain = |s: &str| s.replace('\'', "");
        let known = all.iter().find(|o| plain(&o.text) == plain(&field));
        rows.push(Row {
            groups: kind == "column",
            data_type: known.and_then(|o| o.family).map(str::to_string),
            missing: false,
            to: To::Same,
            field,
        });
    }
    if rows.is_empty() {
        app.status = app
            .lang
            .t(
                "This visual shows no field to replace.",
                "Ce visuel ne montre aucun champ à remplacer.",
            )
            .into();
        return;
    }
    app.cmd.fields = Some(FieldsDialog {
        page: page.to_string(),
        visuals: vec![visual.to_string()],
        rows,
    });
}

/// The command run without its fields (the visual's menu, the palette) opens the dialog.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    if id != REPLACE || params.get("fields").is_some() {
        return false;
    }
    let of = |k: &str| text_of(params, k);
    let at = match (of("page"), of("visual")) {
        (Some(p), Some(v)) => Some((p, v)),
        _ => app
            .cmd
            .visual
            .as_ref()
            .map(|s| (s.page.clone(), s.visual.clone())),
    };
    match at {
        Some((page, visual)) => open(app, &page, &visual),
        None => {
            app.status = app
                .lang
                .t("Select a visual first.", "Sélectionnez d'abord un visuel.")
                .into();
        }
    }
    true
}

/// The command the choices give; `None` when every field stays.
pub fn call(d: &FieldsDialog) -> Option<Call> {
    let fields: Vec<Value> = d
        .rows
        .iter()
        .filter_map(|r| match &r.to {
            To::Same => None,
            To::Field(f) => Some(json!({"from": r.field, "to": f})),
            To::Out => Some(json!({"from": r.field, "to": null})),
        })
        .collect();
    (!fields.is_empty()).then(|| Call {
        id: REPLACE,
        params: json!({"page": d.page, "visuals": d.visuals, "fields": fields}),
    })
}

/// Draws the open dialog.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.fields.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    egui::Window::new(l.t("Choose the fields", "Choisir les champs"))
        .id(egui::Id::unique("bicraft-replace-fields"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 520.0);
            widgets::dialog_body(ui, "bicraft-replace-fields-body", |ui| body(app, ui, &mut d, l));
            let primary = widgets::Primary {
                label: l.t("OK", "OK"),
                enabled: true,
                why: "",
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
            if footer.ok() {
                if let Some(c) = call(&d) {
                    app.run(c, Then::Nothing);
                }
                close = true;
            }
            close |= footer.cancel.clicked();
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    app.cmd.fields = (open && !close).then_some(d);
}

fn body(app: &mut App, ui: &mut Ui, d: &mut FieldsDialog, l: Lang) {
    let t = Tokens::of(app.prefs.theme);
    let intro = if d.rows.iter().any(|r| r.missing) {
        l.t(
            "This report does not have the fields of the visual you pasted. Choose which of yours it shows.",
            "Ce rapport n'a pas les champs du visuel collé. Choisissez lesquels des vôtres il montre.",
        )
    } else {
        l.t(
            "Choose the fields to show in place of these. The look stays.",
            "Choisissez les champs à montrer à la place de ceux-ci. L'apparence reste.",
        )
    };
    ui.label(RichText::new(intro).color(t.text_dim));
    ui.add_space(8.0);
    let all = offered(app);
    let same = |r: &Row| {
        if r.missing {
            l.t("Choose a field…", "Choisir un champ…")
        } else {
            l.t("Keep it", "Le garder")
        }
    };
    let out = l.t("Do not show it", "Ne pas le montrer");
    for (i, r) in d.rows.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.add_sized(
                [200.0, 24.0],
                egui::Label::new(clip(&r.field, 40))
                    .truncate()
                    .halign(egui::Align::LEFT),
            )
            .on_hover_text(&r.field);
            let shown = match &r.to {
                To::Same => same(r).to_string(),
                To::Out => out.to_string(),
                To::Field(f) => f.clone(),
            };
            let name = crate::tr!(
                l,
                "Field to show for {field}",
                "Champ à montrer pour {field}",
                field = r.field
            );
            let picked = egui::ComboBox::from_id_salt(("bicraft-replace-fields", i))
                .selected_text(clip(&shown, 44))
                .width(280.0)
                .height(320.0)
                .show_ui(ui, |ui| {
                    for (to, label) in [(To::Same, same(r)), (To::Out, out)] {
                        ui.selectable_value(&mut r.to, to, label);
                    }
                    ui.separator();
                    for o in choices(&r.clone(), &all) {
                        let label = format!("{} › {}", clip(&o.table, 30), clip(&o.name, 40));
                        ui.selectable_value(&mut r.to, To::Field(o.text.clone()), label);
                    }
                });
            picked
                .response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
        });
    }
}
