//! The title row's own controls: at the left Save (a dot while there are unsaved changes), Undo
//! with History in its menu and Redo; at the right the theme button with its menu (light, dark,
//! high contrast) and Settings, and in a browser the saved file: its download from a server, or
//! Open in Power BI Desktop from `bicraft-cli view`, both with a warning while the session has
//! changes the file does not hold. Each runs the command or opens the window its ribbon or File
//! view entry does.
//!
//! Role: draw command button (ui)

use egui::{Ui, pos2};
use serde_json::json;

use crate::app::App;
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::registry;
use crate::ribbon;
use crate::theme::{Brightness, Tokens};
use crate::widgets::{self, Why};

/// Undo's menu.
const UNDO_MENU: &[&str] = &["edit.history"];
/// Height of the row's arrows, as its icons.
const ARROW_H: f32 = 22.0;

/// Save, Undo and Redo, for an author (the reading views have no file command).
pub fn quick_access(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let unsaved = registry::dirty(app.loaded.as_ref().map(|x| x.snap.as_ref()));
    let save = if unsaved {
        l.t(
            "Save, unsaved changes",
            "Enregistrer, modifications non enregistrées",
        )
    } else {
        l.t("Save", "Enregistrer")
    };
    // a document without a file yet is saved as one: the File view asks where
    let new = app.has_doc() && !app.reads_only() && app.source_path().is_empty();
    let st = if new {
        Ok(())
    } else {
        ribbon::state(app, "file.save")
    };
    let r = command(app, ui, "file.save", &st, Icon::Save, save);
    if unsaved {
        let t = Tokens::of(app.prefs.theme);
        let c = pos2(r.max.x - 4.0, r.min.y + 4.0);
        ui.painter()
            .circle(c, 3.5, t.accent, egui::Stroke::new(1.0, t.chrome));
    }
    let st = ribbon::state(app, "edit.undo");
    command(app, ui, "edit.undo", &st, Icon::Undo, l.t("Undo", "Annuler"));
    let arrow = widgets::split_arrow(ui, l.t("Undo options", "Options d'annulation"), ARROW_H);
    let picked = egui::Popup::menu(&arrow).show(|ui| crate::menus::items(app, ui, UNDO_MENU));
    if let Some(id) = picked.and_then(|r| r.inner) {
        ribbon::invoke(app, id, json!({}));
    }
    let st = ribbon::state(app, "edit.redo");
    command(app, ui, "edit.redo", &st, Icon::Redo, l.t("Redo", "Rétablir"));
}

/// The icon button of command `id`, named `name` with its shortcut, and with the reason when its
/// state `st` greys it. Returns its box.
fn command(
    app: &mut App,
    ui: &mut Ui,
    id: &str,
    st: &Result<(), String>,
    icon: Icon,
    name: &str,
) -> egui::Rect {
    let keys = registry::find(id).and_then(|c| c.shortcut_for(app.caps().reserved_keys));
    let mut tip = name.to_string();
    if let Some(k) = keys {
        tip.push_str(&format!(
            " ({})",
            crate::chord_label::keys(k, app.lang, ui.ctx().os())
        ));
    }
    let r = widgets::icon_toggle(ui, icon, &tip, st.is_ok(), false).why_state(app.lang, st);
    if r.clicked() {
        ribbon::invoke(app, id, json!({}));
    }
    r.rect
}

/// The saved file the server offers this window, and whether changes are not in it.
pub(crate) fn saved_path(app: &App) -> Option<(String, bool)> {
    app.shell.download.as_ref()?;
    let d = app.loaded.as_ref()?.snap.pointer("/source/download")?;
    let path = d.get("path")?.as_str().filter(|p| !p.is_empty())?;
    let unsaved = d.get("unsaved").and_then(|u| u.as_bool()) == Some(true);
    Some((path.to_string(), unsaved))
}

/// Gives the saved file to the browser, and says so.
pub(crate) fn download(app: &mut App) {
    let l = app.lang;
    let Some((path, unsaved)) = saved_path(app) else {
        return;
    };
    if let Some(d) = &app.shell.download {
        d(&path);
    }
    app.status = if unsaved {
        l.t(
            "Downloading the saved file, without the unsaved changes",
            "Téléchargement du fichier enregistré, sans les modifications non enregistrées",
        )
    } else {
        l.t(
            "Downloading the saved file",
            "Téléchargement du fichier enregistré",
        )
    }
    .to_string();
}

/// The window's width from which the saved file's button shows its words beside its icon.
const WORDS_FROM: f32 = 1000.0;

/// The saved file, for a page that has no file of its own: Download on a server
/// (`source.download`, what the caller may read), else Open in Power BI Desktop when the page's
/// viewer allows it.
pub fn saved_file(app: &mut App, ui: &mut Ui) {
    opened(app, ui);
    let Some(snap) = app.loaded.as_ref().map(|x| x.snap.clone()) else {
        return;
    };
    let l = app.lang;
    let unsaved_tip = l.t(
        "The unsaved changes are not in it.",
        "Les modifications non enregistrées n'y sont pas.",
    );
    let text = |v: Option<&serde_json::Value>| v.and_then(|v| v.as_str()).unwrap_or("").to_string();
    if app.shell.download.is_some() {
        let Some(d) = snap.pointer("/source/download").filter(|d| d.is_object()) else {
            return;
        };
        let path = text(d.get("path"));
        let unsaved = d.get("unsaved").and_then(|u| u.as_bool()) == Some(true);
        let label = l.t("Download", "Télécharger");
        let tip = if path.is_empty() {
            no_download(l, &text(d.get("reason")))
        } else {
            let name = crate::app::clip(path.rsplit('/').next().unwrap_or(&path), 80);
            let tip = crate::tr!(
                l,
                "Download the saved file {name}",
                "Télécharger le fichier enregistré {name}",
                name
            );
            if unsaved {
                format!("{tip}\n{unsaved_tip}")
            } else {
                tip
            }
        };
        // (under Share at the foot of an upright phone)
        if !path.is_empty() && crate::phone_foot::holds(app, ui.ctx()) {
            return;
        }
        if file_button(ui, app, Icon::Save, label, &tip, !path.is_empty(), unsaved) {
            download(app);
        }
    } else if app.shell.open_in_desktop.is_some() {
        let desktop = snap.pointer("/source/desktop");
        let path = text(desktop.and_then(|d| d.get("path")));
        let unsaved = desktop.and_then(|d| d.get("unsaved")?.as_bool()) == Some(true);
        let label = l.t("Open in Power BI Desktop", "Ouvrir dans Power BI Desktop");
        let tip = if path.is_empty() {
            let why = text(desktop.and_then(|d| d.get("reason")));
            if why.is_empty() {
                l.t(
                    "Nothing to open: save the session to a file first",
                    "Rien à ouvrir : enregistrez d'abord la session dans un fichier",
                )
                .to_string()
            } else {
                registry::reason_text(&why, l)
            }
        } else {
            let tip = l.t(
                "Open the saved file with this computer's default application",
                "Ouvrir le fichier enregistré avec l'application par défaut de cet ordinateur",
            );
            if unsaved {
                format!("{tip}\n{unsaved_tip}")
            } else {
                tip.to_string()
            }
        };
        let idle = app.opening.is_none();
        if file_button(
            ui,
            app,
            Icon::OpenInDesktop,
            label,
            &tip,
            idle && !path.is_empty(),
            unsaved,
        ) && let Some(open) = &app.shell.open_in_desktop
        {
            let slot = crate::shell::OpenSlot::default();
            open(slot.clone());
            app.opening = Some(slot);
            app.status = l.t("Opening the file…", "Ouverture du fichier…").to_string();
        }
    }
}

/// Why the server offers no download, in the window's language.
fn no_download(l: Lang, why: &str) -> String {
    match why {
        "nothing is saved yet" => l.t("Nothing is saved yet", "Rien n'est encore enregistré"),
        "a project is a folder: its files are listed at ../files/" => l.t(
            "A project is a folder, not one file to download",
            "Un projet est un dossier, pas un fichier à télécharger",
        ),
        "model roles apply to you: the file holds every row" => l.t(
            "Model roles apply to you: the file holds every row",
            "Des rôles du modèle s'appliquent à vous : le fichier contient toutes les lignes",
        ),
        why => return crate::app::clip(why, 200),
    }
    .to_string()
}

/// The saved file's button, with a dot when the session has changes the file does not hold; its
/// words when the window has room. True when clicked.
fn file_button(ui: &mut Ui, app: &App, icon: Icon, label: &str, tip: &str, on: bool, unsaved: bool) -> bool {
    // (its words also in the menu of a narrow window)
    let r = if ui.ctx().content_rect().width() >= WORDS_FROM || crate::phone::narrow(ui.ctx()) {
        widgets::small_button(ui, icon, label, on, false)
    } else {
        widgets::icon_toggle(ui, icon, label, on, false)
    };
    if on && unsaved {
        let t = Tokens::of(app.prefs.theme);
        ui.painter().circle(
            pos2(r.rect.max.x - 4.0, r.rect.min.y + 4.0),
            3.5,
            t.accent,
            egui::Stroke::new(1.0, t.chrome),
        );
    }
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_description(tip.to_string()));
    r.on_hover_text(tip).clicked() && on
}

/// The answer to Open in Power BI Desktop, once it came.
fn opened(app: &mut App, ui: &Ui) {
    let Some(slot) = &app.opening else { return };
    let Some(answer) = slot.borrow_mut().take() else {
        // it comes from the browser's fetch, outside egui's events
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(100));
        return;
    };
    app.opening = None;
    let l = app.lang;
    match answer {
        Ok((path, unsaved)) => {
            let name = path.rsplit(['/', '\\']).next().unwrap_or("");
            let name = crate::app::clip(name, 120);
            app.status = if unsaved {
                crate::tr!(
                    l,
                    "Opening {name}, without the unsaved changes",
                    "Ouverture de {name}, sans les modifications non enregistrées",
                    name
                )
            } else {
                crate::tr!(l, "Opening {name}", "Ouverture de {name}", name)
            };
        }
        Err(why) => {
            app.status.clear();
            app.error = Some(format!("✕ {}", crate::app::clip(&why, 300)));
        }
    }
}

/// The three themes, in the menu's order.
pub(crate) fn themes(l: Lang) -> [(Brightness, &'static str); 3] {
    [
        (Brightness::Light, l.t("Light", "Clair")),
        (Brightness::Dark, l.t("Dark", "Sombre")),
        (Brightness::HighContrast, l.t("High contrast", "Contraste élevé")),
    ]
}

/// The theme button, which switches between light and dark, its menu, and Settings beside it
/// (right to left).
pub fn theme_and_settings(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    if !app.chrome.reading() {
        let label = l.t("Settings", "Paramètres");
        if widgets::icon_toggle(ui, Icon::Settings, label, true, false).clicked() {
            crate::options_dialog::open(app, crate::options_dialog::Page::start(app.has_doc()));
        }
    }
    let now = app.prefs.theme;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let arrow = widgets::split_arrow(ui, l.t("Theme options", "Options de thème"), ARROW_H);
        let mut picked = None;
        let mut logo = false;
        egui::Popup::menu(&arrow).show(|ui| {
            for (b, label) in themes(l) {
                if ui.selectable_label(now == b, label).clicked() {
                    picked = Some(b);
                    ui.close();
                }
            }
            if !app.chrome.reading() {
                ui.separator();
                if ui.button(l.t("Logo…", "Logo…")).clicked() {
                    logo = true;
                    ui.close();
                }
            }
        });
        let (icon, tip) = if now == Brightness::Light {
            (Icon::Moon, l.t("Dark mode", "Mode sombre"))
        } else {
            (Icon::Sun, l.t("Light mode", "Mode clair"))
        };
        if widgets::icon_toggle(ui, icon, tip, true, false).clicked() {
            picked = Some(now.toggled());
        }
        if let Some(b) = picked {
            app.set_theme(b);
        }
        if logo {
            crate::options_dialog::open(app, crate::options_dialog::Page::Appearance);
        }
    });
}
