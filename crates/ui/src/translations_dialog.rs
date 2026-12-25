//! The translation spreadsheets' dialogs (G150), from the Model tab's Translations group and the
//! command palette: Export translations (`translations.export`) and Import translations
//! (`translations.import`).
//!
//! Role: export locale (ui)
//!
//! Export: the cultures to write (the model's, ticked, and one new culture typed for an empty
//! column), the format (.xlsx or .csv) and "only the rows missing a translation"; on the desktop
//! the Save dialog picks the file, in the browser the file is written in the server workspace
//! under the name typed, then downloaded ([`crate::shell::Shell::download`]).
//!
//! Import: the file comes from the shell's upload (the desktop's Open dialog, the browser's file
//! input) or, without one, a typed path; Preview (the command with `preview: true`, which changes
//! nothing) lists the translations it would set (before and after), the cultures it would add,
//! the rows whose object is gone, the stale rows and the cells it cannot use; Apply sets them in
//! one undo step. The result is said in a live region and the status bar.

use std::collections::BTreeSet;

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::shell::{Picked, UploadSlot};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

pub const EXPORT: &str = "translations.export";
pub const IMPORT: &str = "translations.import";
/// The id of the export's output ([`Then::Output`]).
pub const OUTPUT: &str = "translations_export";
/// Largest file uploaded (the command's own limit).
const MAX_FILE_BYTES: usize = 32 << 20;
/// Most entries listed per section of the preview.
const MAX_LISTED: usize = 500;
/// The height of the preview's list.
const LIST_HEIGHT: f32 = 300.0;

/// Which answer the import dialog waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Preview,
    Apply,
}

/// The Export translations dialog while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// The model's cultures ticked.
    pub cultures: BTreeSet<String>,
    /// A culture the model lacks, typed for an empty column (empty: none).
    pub extra: String,
    /// `xlsx` or `csv`.
    pub format: &'static str,
    pub missing_only: bool,
    /// The workspace-relative name typed (the browser).
    pub target: String,
    /// The export ran (its answer is shown).
    pub ran: bool,
}

/// The Import translations dialog while it is open.
#[derive(Debug, Clone, Default)]
pub struct Import {
    /// The file's name (an upload) or the path typed (no upload).
    pub name: String,
    /// The uploaded file in base64 (`None`: the typed path is read).
    pub data: Option<String>,
    /// An upload the shell is doing.
    pub pending: Option<UploadSlot>,
    pub preview: Option<Result<Value, String>>,
    /// What the last Apply did.
    pub said: Option<String>,
}

/// The model's cultures, from the snapshot.
pub fn model_cultures(app: &App) -> Vec<String> {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/cultures"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The ribbon's or the palette's buttons (no file named) open the dialogs.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    match id {
        EXPORT if params.get("out").is_none() => {
            app.output = None;
            app.cmd.translations_export = Some(Export {
                cultures: model_cultures(app).into_iter().collect(),
                extra: String::new(),
                format: "xlsx",
                missing_only: false,
                target: String::new(),
                ran: false,
            });
            true
        }
        IMPORT if params.get("path").is_none() && params.get("data").is_none() => {
            if app.cmd.translations_import.is_none() {
                app.cmd.translations_import = Some(Import::default());
            }
            true
        }
        _ => false,
    }
}

/// The export's parameters for the dialog's values and the file `out`.
pub fn export_call(d: &Export, out: &str) -> Call {
    let mut cultures: Vec<String> = d.cultures.iter().cloned().collect();
    let extra = d.extra.trim();
    if !extra.is_empty() && !cultures.iter().any(|c| c.eq_ignore_ascii_case(extra)) {
        cultures.push(extra.to_string());
    }
    Call {
        id: EXPORT,
        params: json!({
            "out": out,
            "format": d.format,
            "cultures": cultures,
            "missing_only": d.missing_only,
        }),
    }
}

/// The import's parameters: the uploaded bytes or the typed path.
pub fn import_call(d: &Import, preview: bool) -> Call {
    let mut p = match &d.data {
        Some(data) => {
            let mut p = json!({"data": data});
            if let Some(ext) = d.name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())
                && (ext == "csv" || ext == "xlsx")
                && let Some(o) = p.as_object_mut()
            {
                o.insert("format".into(), json!(ext));
            }
            p
        }
        None => json!({"path": d.name.trim()}),
    };
    if preview && let Some(o) = p.as_object_mut() {
        o.insert("preview".into(), json!(true));
    }
    Call {
        id: IMPORT,
        params: p,
    }
}

/// The import dialog's answers.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    let Some(d) = app.cmd.translations_import.as_mut() else {
        return;
    };
    match step {
        Step::Preview => {
            d.preview = Some(r);
            d.said = None;
        }
        Step::Apply => {
            let said = match &r {
                Ok(v) => {
                    let n = v.get("changed").and_then(Value::as_u64).unwrap_or(0);
                    let added = v
                        .get("cultures_added")
                        .and_then(Value::as_array)
                        .map_or(0, Vec::len);
                    crate::tr!(
                        l,
                        "Set {n} translation(s), added {added} culture(s). Undo reverts the import.",
                        "{n} traduction(s) définie(s), {added} culture(s) ajoutée(s). Annuler rétablit l'état d'avant l'import.",
                        n,
                        added
                    )
                }
                Err(e) => format!("✕ {}", clip(e, 600)),
            };
            if r.is_ok() {
                d.preview = None;
            }
            d.said = Some(said.clone());
            app.status = said;
        }
    }
}

/// Takes a finished upload and previews it.
fn poll(app: &mut App) {
    let Some(d) = app.cmd.translations_import.as_mut() else {
        return;
    };
    let Some(slot) = &d.pending else { return };
    let got = slot.borrow_mut().take();
    let Some(got) = got else { return };
    d.pending = None;
    let l = app.lang;
    match got {
        Picked::Cancelled => {}
        Picked::Failed(e) => d.preview = Some(Err(e)),
        Picked::File { name, bytes } if bytes.len() > MAX_FILE_BYTES => {
            d.preview = Some(Err(crate::tr!(
                l,
                "{name}: the file is larger than the limit ({max} MB)",
                "{name} : le fichier dépasse la limite ({max} MB)",
                name,
                max = MAX_FILE_BYTES >> 20
            )));
        }
        Picked::File { name, bytes } => {
            d.name = name;
            d.data = Some(crate::rich::base64(&bytes));
            d.said = None;
            let c = import_call(d, true);
            app.run(c, Then::Translations(Step::Preview));
        }
    }
}

/// Draws the open dialogs and takes a finished upload; every frame.
pub fn show(app: &mut App, ctx: &egui::Context) {
    poll(app);
    if app
        .cmd
        .translations_import
        .as_ref()
        .is_some_and(|d| d.pending.is_some())
    {
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
    show_export(app, ctx);
    show_import(app, ctx);
}

fn show_export(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.translations_export.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    egui::Window::new(l.t("Export translations", "Exporter les traductions"))
        .id(egui::Id::unique("bicraft-translations-export"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 460.0);
            widgets::dialog_body(ui, "bicraft-translations-export-body", |ui| {
                export_body(app, ui, &mut d, l)
            });
            export_footer(app, ui, &mut d, l, &mut close);
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    app.cmd.translations_export = (open && !close).then_some(d);
}

/// A culture ticked or typed: the export has a column.
fn has_culture(d: &Export) -> bool {
    !d.cultures.is_empty() || !d.extra.trim().is_empty()
}

/// Export (with the system's Save dialog when the shell has one) and Cancel.
fn export_footer(app: &mut App, ui: &mut Ui, d: &mut Export, l: Lang, close: &mut bool) {
    let dialog = app.shell.pick_save.is_some();
    let can = has_culture(d);
    let name = d.target.trim().to_string();
    let primary = widgets::Primary {
        label: if dialog {
            l.t("Export…", "Exporter…")
        } else {
            l.t("Export", "Exporter")
        },
        enabled: can && (dialog || crate::remote::safe_relative(&name)),
        why: if can {
            l.t(
                "A workspace-relative name",
                "Un nom relatif à l'espace de travail",
            )
        } else {
            l.t(
                "Tick a culture or type a new one.",
                "Cochez une culture ou saisissez-en une nouvelle.",
            )
        },
    };
    let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
    *close |= footer.cancel.clicked();
    let go = if dialog {
        // the Save dialog answers on this frame or a later one (the window is drawn every frame)
        app.pick_save_at(
            egui::Id::unique("translations.export"),
            footer.ok(),
            l.t("Export translations", "Exporter les traductions"),
            &format!("translations.{}", d.format),
            &[d.format],
        )
        .map(|p| p.display().to_string())
    } else {
        footer.ok().then_some(name)
    };
    if let Some(to) = go {
        let then = if app.shell.download.is_some() {
            Then::Download(OUTPUT, to.clone())
        } else {
            Then::Output(OUTPUT)
        };
        app.run(export_call(d, &to), then);
        d.ran = true;
    }
}

fn export_body(app: &mut App, ui: &mut Ui, d: &mut Export, l: Lang) {
    let t = Tokens::get(ui.ctx());
    ui.label(l.t(
        "A spreadsheet for translators: one row per caption, description and display folder, one column per culture. Nothing is translated automatically.",
        "Un classeur pour les traducteurs : une ligne par légende, description et dossier d'affichage, une colonne par culture. Rien n'est traduit automatiquement.",
    ));
    ui.add_space(6.0);
    ui.label(RichText::new(l.t("Cultures", "Cultures")).font(theme::bold(13.0)));
    let all = model_cultures(app);
    if all.is_empty() {
        ui.label(
            RichText::new(l.t(
                "The model has no culture yet: type one below for an empty column.",
                "Le modèle n'a pas encore de culture : saisissez-en une ci-dessous pour une colonne vide.",
            ))
            .color(t.text_dim),
        );
    }
    ui.horizontal_wrapped(|ui| {
        for c in &all {
            let mut on = d.cultures.contains(c);
            if ui.checkbox(&mut on, c).changed() {
                if on {
                    d.cultures.insert(c.clone());
                } else {
                    d.cultures.remove(c);
                }
            }
        }
    });
    ui.horizontal(|ui| {
        let r = ui.label(l.t("New culture (e.g. de-DE)", "Nouvelle culture (ex. de-DE)"));
        ui.add(
            crate::text_box::TextEdit::singleline(&mut d.extra)
                .char_limit(64)
                .desired_width(120.0),
        )
        .labelled_by(r.id);
    });
    ui.checkbox(
        &mut d.missing_only,
        l.t(
            "Only the rows missing a translation",
            "Seulement les lignes sans traduction",
        ),
    );
    ui.add_space(6.0);
    ui.label(l.t("File format", "Format de fichier"));
    ui.radio_value(&mut d.format, "xlsx", ".xlsx");
    ui.radio_value(
        &mut d.format,
        "csv",
        l.t(
            ".csv (UTF-8, comma-separated)",
            ".csv (UTF-8, séparateur virgule)",
        ),
    );
    if app.shell.pick_save.is_none() {
        ui.add_space(8.0);
        if d.target.is_empty() || !d.target.ends_with(&format!(".{}", d.format)) {
            d.target = format!("translations.{}", d.format);
        }
        ui.horizontal(|ui| {
            let r = ui.label(l.t("File name", "Nom du fichier"));
            ui.add(
                crate::text_box::TextEdit::singleline(&mut d.target)
                    .char_limit(300)
                    .desired_width(220.0),
            )
            .labelled_by(r.id);
        });
    }
    if d.ran
        && let Some((id, r)) = &app.output
        && *id == OUTPUT
    {
        ui.add_space(8.0);
        let text = match r {
            None => l.t("Exporting…", "Export en cours…").to_string(),
            Some(Err(e)) => format!("✕ {}", clip(e, 400)),
            Some(Ok(v)) => {
                let rows = v.get("rows").and_then(Value::as_u64).unwrap_or(0);
                let path = v.get("path").and_then(Value::as_str).unwrap_or("");
                crate::tr!(
                    l,
                    "✓ Written: {path} ({rows} rows)",
                    "✓ Écrit : {path} ({rows} lignes)",
                    path = clip(path, 200),
                    rows
                )
            }
        };
        let color = if text.starts_with('✕') {
            t.err_text
        } else {
            t.text
        };
        let r = ui.label(RichText::new(&text).color(color));
        crate::keyboard::live_region(ui.ctx(), r.id, &text);
    }
}

fn show_import(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.translations_import.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    let mut calls: Vec<(Call, Then)> = Vec::new();
    let mut choose = false;
    let upload = app.shell.upload.is_some();
    egui::Window::new(l.t("Import translations", "Importer les traductions"))
        .id(egui::Id::unique("bicraft-translations-import"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 760.0);
            widgets::dialog_body(ui, "bicraft-translations-import-body", |ui| {
                import_body(ui, &mut d, l, upload, &mut calls, &mut choose)
            });
            import_footer(ui, &d, l, &mut calls, &mut close);
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    // one dialog at a time
    if choose
        && d.pending.is_none()
        && !app.dialog_open()
        && let Some(up) = &app.shell.upload
    {
        let slot: UploadSlot = std::rc::Rc::new(std::cell::RefCell::new(None));
        up(
            l,
            l.t("Import translations", "Importer les traductions"),
            &["xlsx", "csv"],
            MAX_FILE_BYTES,
            slot.clone(),
        );
        d.pending = Some(slot);
    }
    app.cmd.translations_import = (open && !close).then_some(d);
    for (c, then) in calls {
        app.run(c, then);
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or_default()
}

fn count(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(Value::as_u64).unwrap_or(0)
}

/// Apply (once a preview shows changes) and Close.
fn import_footer(ui: &mut Ui, d: &Import, l: Lang, calls: &mut Vec<(Call, Then)>, close: &mut bool) {
    let ready = matches!(&d.preview, Some(Ok(v)) if count(v, "changed") > 0
        || v.get("cultures_added").and_then(Value::as_array).is_some_and(|a| !a.is_empty()));
    let primary = widgets::Primary {
        label: l.t("Apply", "Appliquer"),
        enabled: ready,
        why: l.t(
            "Preview a file with changes first.",
            "Affichez d'abord l'aperçu d'un fichier qui apporte des modifications.",
        ),
    };
    let footer = widgets::dialog_footer(ui, Some(primary), l.t("Close", "Fermer"), |_| {});
    if footer.ok() {
        calls.push((import_call(d, false), Then::Translations(Step::Apply)));
    }
    *close |= footer.cancel.clicked();
}

fn import_body(
    ui: &mut Ui,
    d: &mut Import,
    l: Lang,
    upload: bool,
    calls: &mut Vec<(Call, Then)>,
    choose: &mut bool,
) {
    let t = Tokens::get(ui.ctx());
    ui.label(l.t(
        "A file in the layout Export translations writes (.xlsx or .csv). Empty cells change nothing; nothing is translated automatically.",
        "Un fichier au format qu'écrit Exporter les traductions (.xlsx ou .csv). Les cellules vides ne changent rien ; rien n'est traduit automatiquement.",
    ));
    ui.add_space(6.0);
    let mut preview_now = false;
    if upload {
        ui.horizontal(|ui| {
            let busy = d.pending.is_some();
            if ui
                .add_enabled(
                    !busy,
                    egui::Button::new(l.t("Choose a file…", "Choisir un fichier…")),
                )
                .why(!busy, l.t("Running…", "Exécution…"))
                .clicked()
            {
                *choose = true;
            }
            if !d.name.is_empty() {
                ui.label(clip(&d.name, 120));
            }
        });
    } else {
        ui.horizontal(|ui| {
            let r = ui.label(l.t("File", "Fichier"));
            ui.add(
                crate::text_box::TextEdit::singleline(&mut d.name)
                    .char_limit(1000)
                    .desired_width(460.0),
            )
            .labelled_by(r.id);
            let ok = !d.name.trim().is_empty();
            let b = ui
                .add_enabled(ok, egui::Button::new(l.t("Preview", "Aperçu")))
                .why(
                    ok,
                    l.t("Type a file name first.", "Saisissez d'abord un nom de fichier."),
                );
            if b.clicked() {
                preview_now = true;
            }
        });
    }
    if preview_now {
        d.data = None;
        d.said = None;
        calls.push((import_call(d, true), Then::Translations(Step::Preview)));
    }
    if let Some(said) = &d.said {
        let color = if said.starts_with('✕') {
            t.err_text
        } else {
            t.text
        };
        let r = ui.label(RichText::new(said).color(color));
        crate::keyboard::live_region(ui.ctx(), r.id, said);
    }
    match &d.preview {
        None => {}
        Some(Err(e)) => {
            let text = format!("✕ {}", clip(e, 600));
            let r = ui.label(RichText::new(&text).color(t.err_text));
            crate::keyboard::live_region(ui.ctx(), r.id, &text);
        }
        Some(Ok(v)) => preview_list(ui, v, l, &t),
    }
}

fn preview_list(ui: &mut Ui, v: &Value, l: Lang, t: &Tokens) {
    let added: Vec<&str> = v
        .get("cultures_added")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let (changed, unknown, stale, invalid) = (
        count(v, "changed"),
        count(v, "unknown_count"),
        count(v, "stale_count"),
        count(v, "invalid_count"),
    );
    let summary = crate::tr!(
        l,
        "{changed} translation(s) to set, {count} culture(s) to add; {unknown} row(s) for objects no longer in the model, {stale} stale, {invalid} unusable.",
        "{changed} traduction(s) à définir, {count} culture(s) à ajouter ; {unknown} ligne(s) d'objets absents du modèle, {stale} périmée(s), {invalid} inutilisable(s).",
        changed,
        count = added.len(),
        unknown,
        stale,
        invalid
    );
    let r = ui.label(RichText::new(&summary).font(theme::bold(13.0)));
    crate::keyboard::live_region(ui.ctx(), r.id, &summary);
    if !added.is_empty() {
        ui.label(crate::tr!(
            l,
            "Cultures added: {added}",
            "Cultures ajoutées : {added}",
            added = added.join(", ")
        ));
    }
    let list = |k: &str| -> Vec<Value> {
        v.get(k)
            .and_then(Value::as_array)
            .map(|a| a.iter().take(MAX_LISTED).cloned().collect())
            .unwrap_or_default()
    };
    egui::ScrollArea::vertical()
        .id_salt("bicraft-translations-import-list")
        .max_height(LIST_HEIGHT)
        .show(ui, |ui| {
            for c in list("changes") {
                let before = c.get("before").and_then(Value::as_str).unwrap_or("∅");
                ui.label(format!(
                    "{} · {} {} · {}: {} → {}",
                    s(&c, "culture"),
                    s(&c, "kind"),
                    clip(s(&c, "object"), 80),
                    s(&c, "property"),
                    clip(before, 80),
                    clip(s(&c, "after"), 80)
                ));
            }
            for (key, en, fr) in [
                ("unknown", "Not in the model", "Absent du modèle"),
                (
                    "stale",
                    "Stale (the default text changed)",
                    "Périmé (le texte par défaut a changé)",
                ),
                ("invalid", "Not used", "Non utilisé"),
            ] {
                for x in list(key) {
                    let row = x.get("row").and_then(Value::as_u64).unwrap_or(0);
                    let why = if key == "stale" {
                        format!("{} → {}", clip(s(&x, "file"), 60), clip(s(&x, "model"), 60))
                    } else {
                        clip(s(&x, "reason"), 160)
                    };
                    ui.label(
                        RichText::new(crate::tr!(
                            l,
                            "⚠ row {row} · {what}: {kind} {object} · {why}",
                            "⚠ ligne {row} · {what} : {kind} {object} · {why}",
                            row,
                            what = l.t(en, fr),
                            kind = s(&x, "kind"),
                            object = clip(s(&x, "object"), 80),
                            why
                        ))
                        .color(t.text),
                    );
                }
            }
        });
}
