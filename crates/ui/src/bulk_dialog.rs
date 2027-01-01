//! Bulk model edits (G144): the Find and replace in DAX dialog (`model.replace_dax`) and the New
//! measures from a template dialog (`measure.from_template`), from the Model tab's Calculations
//! group, the command palette and, for templates, the Model explorer's menu on one or several
//! selected measures.
//!
//! Role: edit dax-expression measure (ui)
//!
//! Find and replace: the search, its options and its scope, then Preview (the command with
//! `preview: true`, which changes nothing) lists each object with its expression before and after,
//! the matches highlighted and underlined, whether the new expression validates, and a box to
//! include it. Apply runs the command on the ticked objects only (`objects`): one undo step. The
//! result is said in the status bar, a polite live region.
//!
//! Templates: the base measures to tick, a ready template or a DAX template of one's own with
//! `{measure}`, `{table}` and `{date}`, the name pattern, target table, display folder, format
//! string, date column and what to do with a name already taken; Preview lists the measures it
//! would create, Create makes them (one undo step).

use std::collections::BTreeSet;

use egui::text::{LayoutJob, TextFormat};
use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

pub const REPLACE: &str = "model.replace_dax";
pub const TEMPLATE: &str = "measure.from_template";
/// Most objects and measures listed.
const MAX_LISTED: usize = 2000;
/// Characters of an expression shown before and after.
const MAX_SHOWN: usize = 4000;
/// The height of the result lists.
const LIST_HEIGHT: f32 = 320.0;
/// The height of the templates dialog's fields (they scroll past it).
const FIELDS_HEIGHT: f32 = 380.0;

/// The kinds the dialog offers, with their EN and FR labels (`scope.kinds`).
pub const KINDS: [(&str, &str, &str); 9] = [
    ("measure", "Measures", "Mesures"),
    ("calculated_column", "Calculated columns", "Colonnes calculées"),
    ("calculated_table", "Calculated tables", "Tables calculées"),
    ("calculation_item", "Calculation items", "Éléments de calcul"),
    ("kpi", "KPI expressions", "Expressions d'indicateurs clés"),
    ("function", "DAX functions", "Fonctions DAX"),
    (
        "format_string",
        "Dynamic format strings",
        "Chaînes de format dynamiques",
    ),
    (
        "detail_rows",
        "Detail rows expressions",
        "Expressions des lignes de détail",
    ),
    ("row_filter", "Row filters", "Filtres de lignes"),
];

/// The ready templates (`template`), with their EN and FR labels.
pub const TEMPLATES: [(&str, &str, &str); 4] = [
    ("ytd", "Year to date", "Cumul annuel"),
    ("mtd", "Month to date", "Cumul mensuel"),
    ("previous_year", "Previous year", "Année précédente"),
    (
        "year_over_year_percent",
        "Year-over-year change (%)",
        "Évolution sur un an (%)",
    ),
];

/// Which answer a run of the dialogs waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Find and replace's preview of the search in the key ([`replace_key`]).
    ReplacePreview(String),
    ReplaceApply,
    /// The templates' preview of the values in the key ([`template_key`]).
    TemplatePreview(String),
    TemplateApply,
}

/// The Find and replace in DAX dialog while it is open.
#[derive(Debug, Clone, PartialEq)]
pub struct Replace {
    pub find: String,
    pub replace: String,
    pub regex: bool,
    pub match_case: bool,
    pub whole_word: bool,
    pub kinds: BTreeSet<&'static str>,
    /// Only in this table (empty: every table).
    pub table: String,
    /// Only in this display folder (empty: every folder).
    pub folder: String,
    /// Only objects whose name holds this (empty: every object).
    pub name: String,
    /// The key of the preview last asked for, and its answer.
    pub asked: String,
    pub preview: Option<Result<Value, String>>,
    /// Indexes of the preview's objects left out of Apply.
    pub excluded: BTreeSet<usize>,
    /// What the last Apply did (also said in the status bar).
    pub said: Option<String>,
}

impl Default for Replace {
    fn default() -> Self {
        Self {
            find: String::new(),
            replace: String::new(),
            regex: false,
            match_case: false,
            whole_word: false,
            kinds: ["measure", "calculated_column", "calculated_table"]
                .into_iter()
                .collect(),
            table: String::new(),
            folder: String::new(),
            name: String::new(),
            asked: String::new(),
            preview: None,
            excluded: BTreeSet::new(),
            said: None,
        }
    }
}

/// The New measures from a template dialog while it is open.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Template {
    /// The base measures ticked.
    pub measures: BTreeSet<String>,
    /// A ready template's index in [`TEMPLATES`]; `None`: the DAX template typed.
    pub template: Option<usize>,
    pub expression: String,
    /// The name pattern (empty with a ready template: its own).
    pub name: String,
    /// Target table (empty: each base measure's).
    pub table: String,
    /// Display folder and format string: `None` keeps the base measure's.
    pub folder: Option<String>,
    pub format: Option<String>,
    /// The date column, `'Date'[Date]` (empty: the marked date table's).
    pub date_column: String,
    /// Skip a name already taken (else refuse).
    pub skip: bool,
    /// Typed to narrow the list of measures.
    pub filter: String,
    pub asked: String,
    pub preview: Option<Result<Value, String>>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

/// Every measure of the open model, by name (measure names are unique in a model).
pub fn model_measures(app: &App) -> Vec<String> {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|t| t.get("measures").and_then(Value::as_array).into_iter().flatten())
        .map(|m| s(m, "name").to_string())
        .filter(|n| !n.is_empty())
        .take(MAX_LISTED)
        .collect()
}

// --- Find and replace ---------------------------------------------------------------------------

/// The command's parameters for the dialog's values (`preview` or Apply's ticked objects).
pub fn replace_call(d: &Replace, preview: bool) -> Call {
    let mut scope = serde_json::Map::new();
    scope.insert(
        "kinds".into(),
        json!(
            KINDS
                .iter()
                .map(|k| k.0)
                .filter(|k| d.kinds.contains(k))
                .collect::<Vec<_>>()
        ),
    );
    for (key, v) in [("tables", &d.table), ("display_folders", &d.folder)] {
        if !v.trim().is_empty() {
            scope.insert(key.into(), json!([v.trim()]));
        }
    }
    if !d.name.trim().is_empty() {
        scope.insert("name".into(), json!(d.name.trim()));
    }
    let mut p = json!({
        "find": d.find,
        "replace": d.replace,
        "regex": d.regex,
        "match_case": d.match_case,
        "whole_word": d.whole_word,
        "scope": Value::Object(scope),
    });
    if let Some(o) = p.as_object_mut() {
        if preview {
            o.insert("preview".into(), json!(true));
        } else if let Some(Ok(v)) = &d.preview {
            let picked: Vec<Value> = objects(v)
                .iter()
                .enumerate()
                .filter(|(i, _)| !d.excluded.contains(i))
                .map(|(_, x)| {
                    let mut k = json!({"kind": s(x, "kind"), "table": s(x, "table"), "name": s(x, "name")});
                    if let (Some(m), Some(o)) = (x.get("measure"), k.as_object_mut()) {
                        o.insert("measure".into(), m.clone());
                    }
                    k
                })
                .collect();
            o.insert("objects".into(), Value::Array(picked));
        }
    }
    Call {
        id: REPLACE,
        params: p,
    }
}

/// What a preview is of: the search and its scope.
pub fn replace_key(d: &Replace) -> String {
    replace_call(d, true).params.to_string()
}

fn objects(v: &Value) -> Vec<Value> {
    v.get("objects")
        .and_then(Value::as_array)
        .map(|a| a.iter().take(MAX_LISTED).cloned().collect())
        .unwrap_or_default()
}

/// Opens Find and replace (kept as it was when it is open already).
pub fn open_replace(app: &mut App) {
    if app.cmd.bulk_replace.is_none() {
        app.cmd.bulk_replace = Some(Replace::default());
    }
}

/// The ribbon's or the palette's button (no `find`) opens the dialog; New measures from a
/// template without a template opens its dialog on the measures given, else on the Model
/// view's selected measures.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    match id {
        REPLACE if params.get("find").is_none() => {
            open_replace(app);
            true
        }
        TEMPLATE if params.get("template").is_none() && params.get("expression").is_none() => {
            let mut chosen: BTreeSet<String> = params
                .get("measures")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            if chosen.is_empty() {
                chosen = selected_measures(app).into_iter().collect();
            }
            app.cmd.bulk_template = Some(Template {
                measures: chosen,
                template: Some(0),
                ..Template::default()
            });
            true
        }
        _ => false,
    }
}

/// The measures selected in the Model view.
pub fn selected_measures(app: &App) -> Vec<String> {
    app.model_view
        .selection()
        .into_iter()
        .filter_map(|x| match x {
            crate::model_view::Sel::Measure { name, .. } => Some(name),
            _ => None,
        })
        .collect()
}

/// An answer of either dialog.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    match step {
        Step::ReplacePreview(key) => {
            if let Some(d) = app.cmd.bulk_replace.as_mut()
                && d.asked == key
            {
                d.preview = Some(r);
                d.excluded.clear();
            }
        }
        Step::ReplaceApply => {
            let said = match &r {
                Ok(v) => {
                    let n = v.get("changed").and_then(Value::as_u64).unwrap_or(0);
                    let m = v.get("matches").and_then(Value::as_u64).unwrap_or(0);
                    crate::tr!(
                        l,
                        "Replaced {m} match(es) in {n} object(s). Undo reverts them all.",
                        "{m} occurrence(s) remplacée(s) dans {n} objet(s). Annuler les rétablit toutes.",
                        m,
                        n
                    )
                }
                Err(e) => format!("✕ {}", clip(e, 600)),
            };
            if let Some(d) = app.cmd.bulk_replace.as_mut() {
                d.said = Some(said.clone());
                if r.is_ok() {
                    d.preview = None;
                    d.asked.clear();
                    d.excluded.clear();
                }
            }
            app.status = said;
        }
        Step::TemplatePreview(key) => {
            if let Some(d) = app.cmd.bulk_template.as_mut()
                && d.asked == key
            {
                d.preview = Some(r);
            }
        }
        Step::TemplateApply => match r {
            Ok(v) => {
                let n = v.get("created").and_then(Value::as_array).map_or(0, Vec::len);
                let k = v.get("skipped").and_then(Value::as_array).map_or(0, Vec::len);
                app.status = crate::tr!(
                    l,
                    "Created {n} measure(s), skipped {k}. Undo removes them all.",
                    "{n} mesure(s) créée(s), {k} ignorée(s). Annuler les supprime toutes.",
                    n,
                    k
                );
                app.cmd.bulk_template = None;
            }
            Err(e) => {
                if let Some(d) = app.cmd.bulk_template.as_mut() {
                    d.preview = Some(Err(e.clone()));
                }
                app.status = format!("✕ {}", clip(&e, 600));
            }
        },
    }
}

/// `text` with the byte ranges `spans` highlighted (accent background and an underline, so the
/// match is not shown by colour alone).
pub fn highlighted(text: &str, spans: &[(usize, usize)], t: &Tokens, font: egui::FontId) -> LayoutJob {
    let plain = TextFormat {
        font_id: font.clone(),
        color: t.text,
        ..TextFormat::default()
    };
    let lit = TextFormat {
        font_id: font,
        color: t.text,
        background: t.accent_soft,
        underline: egui::Stroke::new(1.5, t.accent),
        ..TextFormat::default()
    };
    let mut job = LayoutJob::default();
    let mut at = 0usize;
    for &(a, b) in spans {
        let (Some(before), Some(hit)) = (text.get(at..a), text.get(a..b)) else {
            continue;
        };
        job.append(before, 0.0, plain.clone());
        job.append(hit, 0.0, lit.clone());
        at = b;
    }
    job.append(text.get(at..).unwrap_or_default(), 0.0, plain);
    job
}

fn spans(v: &Value, key: &str, len: usize) -> Vec<(usize, usize)> {
    v.get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let a = r.get(0)?.as_u64()? as usize;
            let b = r.get(1)?.as_u64()? as usize;
            (a < b && b <= len).then_some((a, b))
        })
        .collect()
}

/// Draws the open dialogs.
pub fn show(app: &mut App, ctx: &egui::Context) {
    show_replace(app, ctx);
    show_template(app, ctx);
}

fn show_replace(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.bulk_replace.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    let mut calls: Vec<(Call, Then)> = Vec::new();
    egui::Window::new(l.t("Find and replace in DAX", "Rechercher et remplacer dans le DAX"))
        .id(egui::Id::unique("bicraft-replace-dax"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 860.0);
            widgets::dialog_body(ui, "bicraft-replace-dax-body", |ui| {
                replace_body(ui, &mut d, l, &mut calls);
            });
            replace_footer(ui, &d, l, &mut calls, &mut close);
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    app.cmd.bulk_replace = (open && !close).then_some(d);
    for (c, then) in calls {
        app.run(c, then);
    }
}

fn text_row(ui: &mut Ui, label: &str, value: &mut String, width: f32) -> egui::Response {
    ui.horizontal(|ui| {
        let r = ui.label(label);
        ui.add(
            crate::text_box::TextEdit::singleline(value)
                .char_limit(10_000)
                .desired_width(width),
        )
        .labelled_by(r.id)
    })
    .inner
}

/// Whether the preview shown is that of the search as typed.
fn fresh(d: &Replace) -> bool {
    d.asked == replace_key(d) && matches!(d.preview, Some(Ok(_)))
}

/// Apply (the objects kept ticked in the preview) and Close.
fn replace_footer(ui: &mut Ui, d: &Replace, l: Lang, calls: &mut Vec<(Call, Then)>, close: &mut bool) {
    let included = d
        .preview
        .as_ref()
        .and_then(|p| p.as_ref().ok())
        .map_or(0, |v| objects(v).len().saturating_sub(d.excluded.len()));
    let apply = widgets::Primary {
        label: l.t("Apply", "Appliquer"),
        enabled: fresh(d) && included > 0,
        why: l.t(
            "Preview the search first, and keep a change ticked.",
            "Lancez d'abord l'aperçu de la recherche et gardez un changement coché.",
        ),
    };
    let footer = widgets::dialog_footer(ui, Some(apply), l.t("Close", "Fermer"), |_| {});
    if footer.ok() {
        calls.push((replace_call(d, false), Then::Bulk(Step::ReplaceApply)));
    }
    *close |= footer.cancel.clicked();
}

fn replace_body(ui: &mut Ui, d: &mut Replace, l: Lang, calls: &mut Vec<(Call, Then)>) {
    let t = Tokens::get(ui.ctx());
    egui::Grid::new("bicraft-replace-dax-fields")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            for (label, v) in [
                (l.t("Find", "Rechercher"), &mut d.find),
                (l.t("Replace with", "Remplacer par"), &mut d.replace),
            ] {
                let r = ui.label(label);
                ui.add(
                    crate::text_box::TextEdit::singleline(v)
                        .char_limit(10_000)
                        .desired_width(640.0),
                )
                .labelled_by(r.id);
                ui.end_row();
            }
        });
    ui.horizontal(|ui| {
        ui.checkbox(&mut d.match_case, l.t("Match case", "Respecter la casse"));
        ui.checkbox(&mut d.whole_word, l.t("Whole word", "Mot entier"));
        ui.checkbox(
            &mut d.regex,
            l.t(
                "Regular expression ($1 in the replacement)",
                "Expression régulière ($1 dans le remplacement)",
            ),
        );
    });
    ui.add_space(4.0);
    ui.label(RichText::new(l.t("Search in", "Rechercher dans")).font(theme::bold(13.0)));
    ui.horizontal_wrapped(|ui| {
        for (id, en, fr) in KINDS {
            let mut on = d.kinds.contains(id);
            if ui.checkbox(&mut on, l.t(en, fr)).changed() {
                if on {
                    d.kinds.insert(id);
                } else {
                    d.kinds.remove(id);
                }
            }
        }
    });
    ui.horizontal(|ui| {
        text_row(
            ui,
            l.t("Only in table", "Seulement dans la table"),
            &mut d.table,
            150.0,
        );
        text_row(
            ui,
            l.t("Display folder", "Dossier d'affichage"),
            &mut d.folder,
            150.0,
        );
        text_row(ui, l.t("Name contains", "Le nom contient"), &mut d.name, 150.0);
    });
    ui.add_space(6.0);
    let key = replace_key(d);
    let ready = !d.find.is_empty() && !d.kinds.is_empty();
    if ui
        .add_enabled(ready, egui::Button::new(l.t("Preview", "Aperçu")))
        .why(
            ready,
            l.t(
                "Type a text to find, and tick where to look.",
                "Saisissez un texte à rechercher et cochez où chercher.",
            ),
        )
        .clicked()
    {
        d.asked.clone_from(&key);
        d.said = None;
        calls.push((
            replace_call(d, true),
            Then::Bulk(Step::ReplacePreview(key.clone())),
        ));
    }
    if !fresh(d) && d.preview.is_some() && d.asked != key {
        ui.label(
            RichText::new(l.t(
                "The search changed: preview it again before applying.",
                "La recherche a changé : relancez l'aperçu avant d'appliquer.",
            ))
            .color(t.text_dim),
        );
    }
    if let Some(said) = &d.said {
        let r = ui.label(RichText::new(said).color(if said.starts_with('✕') {
            t.err_text
        } else {
            t.text
        }));
        crate::keyboard::live_region(ui.ctx(), r.id, said);
    }
    match &d.preview {
        None => {}
        Some(Err(e)) => {
            let text = format!("✕ {}", clip(e, 600));
            let r = ui.label(RichText::new(&text).color(t.err_text));
            crate::keyboard::live_region(ui.ctx(), r.id, &text);
        }
        Some(Ok(v)) => {
            let list = objects(v);
            let invalid = v.get("invalid").and_then(Value::as_u64).unwrap_or(0);
            let matches = v.get("matches").and_then(Value::as_u64).unwrap_or(0);
            let summary = crate::tr!(
                l,
                "{matches} match(es) in {count} object(s); {invalid} would not validate.",
                "{matches} occurrence(s) dans {count} objet(s) ; {invalid} ne seraient pas valides.",
                matches,
                count = list.len(),
                invalid
            );
            let r = ui.label(RichText::new(&summary).font(theme::bold(13.0)));
            crate::keyboard::live_region(ui.ctx(), r.id, &summary);
            let mono = egui::TextStyle::Monospace.resolve(ui.style());
            egui::ScrollArea::vertical()
                .id_salt("bicraft-replace-dax-list")
                .max_height(LIST_HEIGHT)
                .show(ui, |ui| {
                    for (i, o) in list.iter().enumerate() {
                        let label = s(o, "label").to_string();
                        let valid = o.get("valid") != Some(&Value::Bool(false));
                        ui.horizontal(|ui| {
                            let mut on = !d.excluded.contains(&i);
                            let a11y = crate::tr!(l, "Include {label}", "Inclure {label}", label);
                            let r = ui
                                .checkbox(&mut on, RichText::new(clip(&label, 120)).font(theme::bold(13.0)));
                            r.widget_info(|| {
                                egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, &a11y)
                            });
                            if r.changed() {
                                if on {
                                    d.excluded.remove(&i);
                                } else {
                                    d.excluded.insert(i);
                                }
                            }
                            let n = o.get("matches").and_then(Value::as_u64).unwrap_or(0);
                            ui.label(RichText::new(format!("× {n}")).color(t.text_dim));
                            if !valid {
                                ui.label(
                                    RichText::new(format!("✕ {}", l.t("invalid DAX", "DAX non valide")))
                                        .color(t.err_text),
                                );
                            }
                        });
                        ui.indent(("bicraft-replace-dax-obj", i), |ui| {
                            for (word, key, spans_key) in [
                                (
                                    l.t("Before", "Avant##text before the change"),
                                    "before",
                                    "spans_before",
                                ),
                                (
                                    l.t("After", "Après##text after the change"),
                                    "after",
                                    "spans_after",
                                ),
                            ] {
                                let full = s(o, key);
                                let text = full.get(..MAX_SHOWN).unwrap_or(full);
                                let sp = spans(o, spans_key, text.len());
                                ui.horizontal_top(|ui| {
                                    ui.label(RichText::new(word).color(t.text_dim));
                                    let r = ui.label(highlighted(text, &sp, &t, mono.clone()));
                                    let a11y = format!("{word}: {text}");
                                    r.widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::Label, true, &a11y)
                                    });
                                });
                            }
                        });
                        ui.separator();
                    }
                });
        }
    }
}

// --- New measures from a template --------------------------------------------------------------

/// The command's parameters for the dialog's values.
pub fn template_call(d: &Template, preview: bool) -> Call {
    let mut p = serde_json::Map::new();
    p.insert("measures".into(), json!(d.measures.iter().collect::<Vec<_>>()));
    match d.template.and_then(|i| TEMPLATES.get(i)) {
        Some((id, ..)) => {
            p.insert("template".into(), json!(id));
        }
        None => {
            p.insert("expression".into(), json!(d.expression));
        }
    }
    let opt = |p: &mut serde_json::Map<String, Value>, k: &str, v: &str| {
        if !v.trim().is_empty() {
            p.insert(k.into(), json!(v.trim()));
        }
    };
    opt(&mut p, "name", &d.name);
    opt(&mut p, "table", &d.table);
    opt(&mut p, "date_column", &d.date_column);
    if let Some(f) = &d.folder {
        p.insert("display_folder".into(), json!(f));
    }
    if let Some(f) = &d.format {
        p.insert("format_string".into(), json!(f));
    }
    if d.skip {
        p.insert("on_conflict".into(), json!("skip"));
    }
    if preview {
        p.insert("preview".into(), json!(true));
    }
    Call {
        id: TEMPLATE,
        params: Value::Object(p),
    }
}

pub fn template_key(d: &Template) -> String {
    template_call(d, true).params.to_string()
}

fn show_template(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.bulk_template.take() else {
        return;
    };
    let l = app.lang;
    let all = model_measures(app);
    let mut open = true;
    let mut close = false;
    let mut calls: Vec<(Call, Then)> = Vec::new();
    egui::Window::new(l.t(
        "New measures from a template",
        "Nouvelles mesures depuis un gabarit",
    ))
    .id(egui::Id::unique("bicraft-measure-template"))
    .collapsible(false)
    .resizable(false)
    .open(&mut open)
    .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
    .show(ctx, |ui| {
        widgets::dialog_width(ui, 860.0);
        widgets::dialog_body(ui, "bicraft-measure-template-body", |ui| {
            template_body(ui, &mut d, &all, l, &mut calls);
        });
        template_footer(ui, &d, l, &mut calls, &mut close);
    });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    app.cmd.bulk_template = (open && !close).then_some(d);
    for (c, then) in calls {
        app.run(c, then);
    }
}

/// A text kept from the base measure (`None`) or set: a box to keep it, and the text.
fn inherit_row(ui: &mut Ui, l: Lang, label: &str, v: &mut Option<String>) {
    ui.horizontal(|ui| {
        let mut keep = v.is_none();
        let text = crate::tr!(
            l,
            "{label}: the base measure's",
            "{label} : comme la mesure de base",
            label
        );
        if ui.checkbox(&mut keep, text).changed() {
            *v = if keep { None } else { Some(String::new()) };
        }
        if let Some(x) = v.as_mut() {
            let r = ui.label(label);
            ui.add(
                crate::text_box::TextEdit::singleline(x)
                    .char_limit(1000)
                    .desired_width(220.0),
            )
            .labelled_by(r.id);
        }
    });
}

fn template_body(ui: &mut Ui, d: &mut Template, all: &[String], l: Lang, calls: &mut Vec<(Call, Then)>) {
    let t = Tokens::get(ui.ctx());
    // the fields scroll, so the preview stays near on a small screen
    egui::ScrollArea::vertical()
        .id_salt("bicraft-measure-template-fields")
        .max_height(FIELDS_HEIGHT)
        .show(ui, |ui| template_fields(ui, d, all, l, &t));
    ui.add_space(6.0);
    template_actions(ui, d, l, &t, calls);
}

/// Whether a base measure is ticked and there is a template to apply to it.
fn template_ready(d: &Template) -> bool {
    !d.measures.is_empty() && (d.template.is_some() || !d.expression.trim().is_empty())
}

/// Create and Close.
fn template_footer(ui: &mut Ui, d: &Template, l: Lang, calls: &mut Vec<(Call, Then)>, close: &mut bool) {
    let create = widgets::Primary {
        label: l.t("Create", "Créer"),
        enabled: template_ready(d),
        why: l.t(
            "Tick a base measure, and write the template if it is your own.",
            "Cochez une mesure de base, et écrivez le gabarit s'il s'agit du vôtre.",
        ),
    };
    let footer = widgets::dialog_footer(ui, Some(create), l.t("Close", "Fermer"), |_| {});
    if footer.ok() {
        calls.push((template_call(d, false), Then::Bulk(Step::TemplateApply)));
    }
    *close |= footer.cancel.clicked();
}

fn template_fields(ui: &mut Ui, d: &mut Template, all: &[String], l: Lang, t: &Tokens) {
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(260.0);
            let title = crate::tr!(l, "Base measures ({count} ticked)", "Mesures de base ({count} cochées)", count = d.measures.len());
            ui.label(RichText::new(title).font(theme::bold(13.0)));
            text_row(ui, l.t("Filter", "Filtrer"), &mut d.filter, 160.0);
            let f = bicraft_env::letters::searched(&d.filter);
            egui::ScrollArea::vertical()
                .id_salt("bicraft-measure-template-bases")
                .max_height(LIST_HEIGHT)
                .show(ui, |ui| {
                    if all.is_empty() {
                        ui.label(RichText::new(l.t("The model has no measure.", "Le modèle n'a aucune mesure.")).color(t.text_dim));
                    }
                    for n in all.iter().filter(|n| f.is_empty() || bicraft_env::letters::searched(n).contains(&f)) {
                        let mut on = d.measures.contains(n);
                        if ui.checkbox(&mut on, clip(n, 60)).changed() {
                            if on {
                                d.measures.insert(n.clone());
                            } else {
                                d.measures.remove(n);
                            }
                        }
                    }
                });
        });
        ui.separator();
        ui.vertical(|ui| {
            ui.label(RichText::new(l.t("Template", "Gabarit")).font(theme::bold(13.0)));
            ui.horizontal_wrapped(|ui| {
                for (i, (_, en, fr)) in TEMPLATES.iter().enumerate() {
                    if ui.radio(d.template == Some(i), l.t(en, fr)).clicked() {
                        d.template = Some(i);
                    }
                }
                if ui
                    .radio(d.template.is_none(), l.t("DAX template of my own", "Mon propre gabarit DAX"))
                    .clicked()
                {
                    d.template = None;
                }
            });
            if d.template.is_none() {
                ui.label(
                    RichText::new(l.t(
                        "{measure} is the base measure's name (inside brackets), {table} its table, {date} the date column.",
                        "{measure} est le nom de la mesure de base (entre crochets), {table} sa table, {date} la colonne de dates.",
                    ))
                    .color(t.text_dim),
                );
                let r = ui.label(l.t("DAX template", "Gabarit DAX"));
                ui.add(
                    crate::text_box::TextEdit::multiline(&mut d.expression)
                        .code_editor()
                        .lock_focus(false)
                        .char_limit(100_000)
                        .desired_rows(3)
                        .desired_width(540.0),
                )
                .labelled_by(r.id);
            }
            text_row(ui, l.t("Name pattern", "Modèle de nom"), &mut d.name, 220.0);
            if d.template.is_some() && d.name.trim().is_empty() {
                ui.label(
                    RichText::new(l.t("Empty: the template's own, such as {measure} YTD.", "Vide : celui du gabarit, par exemple {measure} YTD."))
                        .color(t.text_dim),
                );
            }
            text_row(ui, l.t("Target table", "Table cible"), &mut d.table, 220.0);
            inherit_row(ui, l, l.t("Display folder", "Dossier d'affichage"), &mut d.folder);
            inherit_row(ui, l, l.t("Format string", "Chaîne de format"), &mut d.format);
            text_row(ui, l.t("Date column", "Colonne de dates"), &mut d.date_column, 220.0);
            ui.checkbox(
                &mut d.skip,
                l.t(
                    "Skip a name already taken (otherwise nothing is created)",
                    "Ignorer un nom déjà pris (sinon rien n'est créé)",
                ),
            );
        });
    });
}

fn template_actions(ui: &mut Ui, d: &mut Template, l: Lang, t: &Tokens, calls: &mut Vec<(Call, Then)>) {
    let key = template_key(d);
    if ui
        .add_enabled(template_ready(d), egui::Button::new(l.t("Preview", "Aperçu")))
        .why(
            template_ready(d),
            l.t(
                "Tick a base measure, and write the template if it is your own.",
                "Cochez une mesure de base, et écrivez le gabarit s'il s'agit du vôtre.",
            ),
        )
        .clicked()
    {
        d.asked.clone_from(&key);
        calls.push((
            template_call(d, true),
            Then::Bulk(Step::TemplatePreview(key.clone())),
        ));
    }
    match &d.preview {
        None => {}
        Some(Err(e)) => {
            let text = format!("✕ {}", clip(e, 600));
            let r = ui.label(RichText::new(&text).color(t.err_text));
            crate::keyboard::live_region(ui.ctx(), r.id, &text);
        }
        Some(Ok(v)) => {
            let created = v
                .get("created")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let skipped = v
                .get("skipped")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let summary = crate::tr!(
                l,
                "{count} measure(s) to create, {count2} skipped.",
                "{count} mesure(s) à créer, {count2} ignorée(s).",
                count = created.len(),
                count2 = skipped.len()
            );
            let r = ui.label(RichText::new(&summary).font(theme::bold(13.0)));
            crate::keyboard::live_region(ui.ctx(), r.id, &summary);
            egui::ScrollArea::vertical()
                .id_salt("bicraft-measure-template-list")
                .max_height(LIST_HEIGHT - 80.0)
                .show(ui, |ui| {
                    for c in created.iter().take(MAX_LISTED) {
                        ui.horizontal_top(|ui| {
                            let valid = c.get("valid") != Some(&Value::Bool(false));
                            ui.label(RichText::new(clip(s(c, "measure"), 80)).font(theme::bold(13.0)));
                            if !valid {
                                ui.label(
                                    RichText::new(format!("✕ {}", l.t("invalid DAX", "DAX non valide")))
                                        .color(t.err_text),
                                );
                            }
                            ui.label(RichText::new(clip(s(c, "expression"), MAX_SHOWN)).monospace());
                        });
                    }
                    for k in skipped.iter().take(MAX_LISTED) {
                        ui.label(
                            RichText::new(crate::tr!(
                                l,
                                "Skipped {measure}: {reason}",
                                "Ignorée {measure} : {reason}",
                                measure = s(k, "measure"),
                                reason = clip(s(k, "reason"), 200)
                            ))
                            .color(t.text_dim),
                        );
                    }
                });
        }
    }
}
