//! The Export data dialog of a visual (its "More options" menu and right-click, as Power BI's
//! visual header): which data (summarized, or underlying when the report's export setting
//! allows it), which format (.xlsx up to 150,000 rows, .csv up to 30,000), where; it runs
//! `visual.export_data`. On the desktop the Save dialog picks the file; in the browser on a
//! server the server exports the data as this view shows it (its slicers, View as, a reader's
//! model roles) and the browser downloads the file, for readers and editors alike, with nothing
//! written in the workspace ([`crate::shell::Shell::view_exports`]).

use egui::{RichText, Ui};
use serde_json::Value;

use crate::App;
use crate::actions;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// The id of the dialog's output ([`Then::Output`]).
pub const OUTPUT: &str = "export_data";

/// The dialog's state while it is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportData {
    pub page: String,
    pub visual: String,
    /// `summarized` or `underlying`.
    pub kind: &'static str,
    /// `xlsx` or `csv`.
    pub format: &'static str,
    /// The formatted numbers of a .csv are written in the window's language, not in the report's.
    pub own_numbers: bool,
    /// The workspace-relative name typed (the browser).
    pub target: String,
    /// The export ran (its answer is shown).
    pub ran: bool,
}

/// Opens the dialog for the selected visual (nothing when none is selected).
pub fn open(app: &mut App) {
    let Some(sel) = app.cmd.visual.clone() else {
        app.status = app
            .lang
            .t("Select a visual first.", "Sélectionnez d'abord un visuel.")
            .to_string();
        return;
    };
    app.output = None;
    app.cmd.export_data = Some(ExportData {
        page: sel.page,
        visual: sel.visual,
        kind: "summarized",
        format: "xlsx",
        own_numbers: false,
        target: String::new(),
        ran: false,
    });
}

/// The report's language and the window's, when they write numbers otherwise: `1,234.50` or `1 234,50`.
fn languages(app: &App) -> Option<(String, String)> {
    let model = app.loaded.as_ref()?.snap.pointer("/model/culture")?.as_str()?;
    let of = bicraft_locale::Locale::find;
    let (report, window) = (of(model)?, of(&app.ui_tag)?);
    let marks = |l: &bicraft_locale::Locale| (l.decimal, l.group);
    (marks(report) != marks(window)).then(|| (model.to_string(), app.ui_tag.clone()))
}

/// The report's export setting from the snapshot (`AllowSummarized` when unknown).
pub fn mode(app: &App) -> String {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/export_data_mode"))
        .and_then(Value::as_str)
        .unwrap_or("AllowSummarized")
        .to_string()
}

/// Why an export was refused, in the window's language for the refusals of a role or a policy
/// (the report's export setting, a reader's access, model roles, a viewer without
/// interactions); other errors as the source gave them.
pub(crate) fn reason(l: Lang, e: &str) -> String {
    let known = if e.contains("does not allow exporting") {
        Some(l.t(
            "This report does not allow exporting data (File > Export > Export data setting).",
            "Ce rapport n'autorise pas l'export des données (Fichier > Exporter > Paramètre d'export des données).",
        ))
    } else if e.contains("allows summarized data only") {
        Some(l.t(
            "The report's export setting allows summarized data only.",
            "Le paramètre d'export du rapport n'autorise que les données résumées.",
        ))
    } else if e.contains("not available to a reader") {
        Some(l.t(
            "Your access to this workspace (reader) does not allow this export.",
            "Votre accès à cet espace de travail (lecteur) n'autorise pas cet export.",
        ))
    } else if e.contains("model roles apply to you") {
        Some(l.t(
            "Model roles apply to you: the model documentation, a converted file and a redacted copy hold the objects and rows they hide, so they are not offered to you.",
            "Des rôles du modèle s'appliquent à vous : la documentation du modèle, un fichier converti et une copie anonymisée contiennent les objets et les lignes qu'ils masquent, ils ne vous sont donc pas proposés.",
        ))
    } else if e.contains("viewer is read-only") {
        Some(l.t(
            "This view is read-only on its server (no interactions), so it cannot export.",
            "Cette vue est en lecture seule sur son serveur (sans interactions) : elle ne peut pas exporter.",
        ))
    } else {
        None
    };
    known.map_or_else(|| clip(&crate::engine_words::said(l, e), 400), str::to_string)
}

/// A file-name-safe stem from a visual's title or name.
pub(crate) fn stem(s: &str) -> String {
    let t: String = s
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(60)
        .collect();
    let t = t.trim();
    if t.is_empty() {
        "data".into()
    } else {
        bicraft_env::files::no_device(t.to_string())
    }
}

/// The visual's title (else its type's name) for the dialog's heading and the file name.
fn title(app: &App, page: &str, visual: &str) -> String {
    let Some(snap) = app.loaded.as_ref().map(|l| &l.snap) else {
        return visual.to_string();
    };
    snap.pointer("/report/pages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|p| p.get("name").and_then(Value::as_str) == Some(page))
        .flat_map(|p| p.get("visuals").and_then(Value::as_array).into_iter().flatten())
        .find(|v| v.get("name").and_then(Value::as_str) == Some(visual))
        .map_or_else(|| visual.to_string(), |v| crate::panes::visual_label(app, v))
}

/// Draws the dialog when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut st) = app.cmd.export_data.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    egui::Window::new(l.t("Export data", "Exporter les données"))
        .id(egui::Id::unique("bicraft-export-data"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 420.0);
            widgets::dialog_body(ui, "bicraft-export-data-body", |ui| body(app, ui, &mut st, l));
            footer(app, ui, &mut st, l, &mut close);
        });
    app.cmd.export_data = (open && !close && !crate::keyboard::escape(ctx)).then_some(st);
}

/// Download or Export (with the system's Save dialog when the shell has one) and Cancel.
fn footer(app: &mut App, ui: &mut Ui, st: &mut ExportData, l: Lang, close: &mut bool) {
    let can = mode(app) != "None";
    let refused = l.t(
        "This report does not allow exporting data.",
        "Ce rapport n'autorise pas l'export des données.",
    );
    let culture = languages(app)
        .filter(|_| st.own_numbers && st.format == "csv")
        .map(|(_, window)| window);
    let view = app.shell.view_exports;
    let dialog = !view && app.shell.pick_save.is_some();
    let name = st.target.trim().to_string();
    let primary = widgets::Primary {
        label: if view {
            l.t("Download", "Télécharger")
        } else if dialog {
            l.t("Export…", "Exporter…")
        } else {
            l.t("Export", "Exporter")
        },
        enabled: can && (view || dialog || crate::remote::safe_relative(&name)),
        why: if can {
            l.t(
                "A workspace-relative name",
                "Un nom relatif à l'espace de travail",
            )
        } else {
            refused
        },
    };
    let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
    *close |= footer.cancel.clicked();
    // the browser on a server: the server exports this view's data, the browser downloads it
    if view {
        if footer.ok() {
            let mut action = actions::view_export_data(&st.page, &st.visual, st.kind, st.format);
            if let Some(c) = culture {
                action["format_culture"] = serde_json::json!(c);
            }
            app.export_view("visual.export_data", action, OUTPUT);
            st.ran = true;
        }
        return;
    }
    let go = if dialog {
        // the Save dialog answers on this frame or a later one (the window is drawn every frame)
        let default = format!("{}.{}", stem(&title(app, &st.page, &st.visual)), st.format);
        app.pick_save_at(
            egui::Id::unique("export_dialog.data"),
            footer.ok(),
            l.t("Export data", "Exporter les données"),
            &default,
            &[st.format],
        )
        .map(|p| p.display().to_string())
    } else {
        footer.ok().then_some(name)
    };
    if let Some(to) = go {
        let mut c = actions::visual_export_data(&st.page, &st.visual, st.kind, &to);
        if let Some(culture) = culture {
            c.params["format_culture"] = serde_json::json!(culture);
        }
        let then = if app.shell.download.is_some() {
            Then::Download(OUTPUT, to)
        } else {
            Then::Output(OUTPUT)
        };
        app.run(c, then);
        st.ran = true;
    }
}

fn body(app: &mut App, ui: &mut Ui, st: &mut ExportData, l: Lang) {
    let t = Tokens::of(app.prefs.theme);
    let name = title(app, &st.page, &st.visual);
    ui.label(RichText::new(clip(&name, 80)).font(theme::bold(14.0)));
    ui.add_space(6.0);
    let mode = mode(app);
    if mode == "None" {
        ui.label(
            RichText::new(l.t(
                "⚠ This report does not allow exporting data (File > Export > Export data setting).",
                "⚠ Ce rapport n'autorise pas l'export des données (Fichier > Exporter > Paramètre d'export des données).",
            ))
            .color(t.warn),
        );
    }
    let underlying_ok = mode == "AllowSummarizedAndUnderlying";
    if !underlying_ok && st.kind == "underlying" {
        st.kind = "summarized";
    }
    ui.label(l.t(
        "Which data do you want to export?",
        "Quelles données voulez-vous exporter ?",
    ));
    ui.radio_value(
        &mut st.kind,
        "current_layout",
        l.t(
            "Data with current layout: the visual's shape (a matrix's rows and columns), .xlsx only",
            "Données avec la disposition actuelle : la forme du visuel (lignes et colonnes d'une matrice), .xlsx seulement",
        ),
    );
    if st.kind == "current_layout" {
        st.format = "xlsx";
    }
    ui.radio_value(
        &mut st.kind,
        "summarized",
        l.t(
            "Summarized data: what the visual shows",
            "Données résumées : ce que montre le visuel",
        ),
    );
    let r = ui.add_enabled(
        underlying_ok,
        egui::RadioButton::new(
            st.kind == "underlying",
            l.t(
                "Underlying data: the rows behind it, not aggregated",
                "Données sous-jacentes : les lignes qui le composent, sans agrégation",
            ),
        ),
    );
    if r.clicked() {
        st.kind = "underlying";
    }
    if !underlying_ok {
        r.why_disabled(l.t(
            "The report's export setting allows summarized data only.",
            "Le paramètre d'export du rapport n'autorise que les données résumées.",
        ));
    }
    ui.add_space(6.0);
    ui.label(l.t("File format", "Format de fichier"));
    ui.radio_value(
        &mut st.format,
        "xlsx",
        l.t(".xlsx (up to 150,000 rows)", ".xlsx (jusqu'à 150 000 lignes)"),
    );
    // a CSV file has no layout
    let csv_ok = st.kind != "current_layout";
    let r = ui.add_enabled(
        csv_ok,
        egui::RadioButton::new(
            st.format == "csv",
            l.t(".csv (up to 30,000 rows)", ".csv (jusqu'à 30 000 lignes)"),
        ),
    );
    let r = r.why(
        csv_ok,
        l.t(
            "A .csv file keeps no layout.",
            "Un fichier .csv ne garde pas la disposition.",
        ),
    );
    if r.clicked() {
        st.format = "csv";
    }
    // (a workbook's numbers are numbers: the spreadsheet writes them in its own language)
    if st.format == "csv"
        && let Some((report, window)) = languages(app)
    {
        ui.add_space(6.0);
        ui.label(l.t(
            "Formatted numbers as written in",
            "Nombres mis en forme, écrits comme en",
        ));
        ui.radio_value(
            &mut st.own_numbers,
            false,
            crate::tr!(
                l,
                "the report's language ({language})",
                "la langue du rapport ({language})",
                language = report
            ),
        );
        ui.radio_value(
            &mut st.own_numbers,
            true,
            crate::tr!(
                l,
                "this window's language ({language})",
                "la langue de cette fenêtre ({language})",
                language = window
            ),
        );
    }
    if !app.shell.view_exports && app.shell.pick_save.is_none() {
        ui.add_space(10.0);
        if st.target.is_empty() || !st.target.ends_with(&format!(".{}", st.format)) {
            st.target = format!("{}.{}", stem(&name), st.format);
        }
        ui.horizontal(|ui| {
            let name = ui.label(l.t("File name", "Nom du fichier")).id;
            ui.add(
                crate::text_box::TextEdit::singleline(&mut st.target)
                    .char_limit(300)
                    .desired_width(220.0),
            )
            .labelled_by(name);
        });
    }
    if st.ran
        && let Some((id, r)) = &app.output
        && *id == OUTPUT
    {
        ui.add_space(8.0);
        match r {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(l.t("Exporting…", "Export en cours…"));
                });
            }
            Some(Err(e)) => {
                ui.label(RichText::new(format!("✕ {}", reason(l, e))).color(t.err));
            }
            Some(Ok(v)) => {
                let rows = v.get("rows").and_then(Value::as_u64).unwrap_or(0);
                // a view's export names the file downloaded; a written one, its path
                let (done, file) = match v.get("download").and(v.get("name")).and_then(Value::as_str) {
                    Some(name) => (l.t("Downloaded:", "Téléchargé :"), name),
                    None => (
                        l.t("Written:", "Écrit :"),
                        v.get("path").and_then(Value::as_str).unwrap_or(""),
                    ),
                };
                ui.label(
                    RichText::new(crate::tr!(
                        l,
                        "✓ {done} {file} ({rows} rows)",
                        "✓ {done} {file} ({rows} lignes)",
                        done,
                        file = clip(file, 200),
                        rows
                    ))
                    .color(t.ok),
                );
                crate::past_currency::show(ui, crate::past_currency::said(v, l).as_deref(), t.text);
                show_warnings(ui, l, v, t.warn);
            }
        }
    }
}

/// What the answer `v` of an export says that its file lacks, or has otherwise than shown, in the window's language.
/// The amounts past the largest one have a line of their own ([`crate::past_currency`]).
pub(crate) fn warnings(l: Lang, v: &Value) -> Vec<String> {
    let past = v.get("past_currency").and_then(Value::as_array);
    let of_past = |said: &str| {
        let names = past.into_iter().flatten().filter_map(Value::as_str);
        names
            .filter_map(|n| said.strip_prefix(n))
            .any(|rest| rest.starts_with(": Past the largest amount"))
    };
    let said = v.get("warnings").and_then(Value::as_array).into_iter().flatten();
    said.filter_map(Value::as_str)
        .filter(|w| !of_past(w))
        .take(50)
        .map(|w| format!("⚠ {}", clip(&crate::engine_words::said(l, w), 600)))
        .collect()
}

/// [`warnings`], each on a line.
pub(crate) fn show_warnings(ui: &mut Ui, l: Lang, v: &Value, color: egui::Color32) {
    for text in warnings(l, v) {
        let r = ui.label(RichText::new(&text).color(color));
        crate::keyboard::live_region(ui.ctx(), r.id, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stems_are_safe() {
        assert_eq!(stem("Sales / Region"), "Sales _ Region");
        assert_eq!(stem("///"), "___");
        assert_eq!(stem("   "), "data");
        assert_eq!(stem("Con"), "_Con");
    }
}
