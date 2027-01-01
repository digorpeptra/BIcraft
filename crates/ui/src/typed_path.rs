//! The path of a file typed by hand, where the system has no file dialog (a Linux desktop without a portal): the
//! window says so and asks for the path, which goes where the dialog's answer would have gone
//! ([`crate::dialogs`]).
//!
//! Role: draw dialog path (ui)

use std::path::{Path, PathBuf};

use egui::RichText;

use crate::App;
use crate::shell::PathSlot;
use crate::theme::Tokens;
use crate::widgets;

/// What the path is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    Open,
    Folder,
    Save,
}

/// The question, while it is open.
pub struct Typed {
    slot: PathSlot,
    what: For,
    title: String,
    text: String,
    /// The box takes the focus at the next frame.
    fresh: bool,
    problem: Option<String>,
}

impl Typed {
    pub(crate) fn new(slot: PathSlot, what: For, title: &str, text: String) -> Typed {
        Typed {
            slot,
            what,
            title: title.to_string(),
            text,
            fresh: true,
            problem: None,
        }
    }

    fn answer(&self, path: Option<PathBuf>) {
        if let Ok(mut s) = self.slot.try_borrow_mut() {
            *s = Some(path);
        }
    }
}

/// The path typed, or why it is none (English, French).
fn checked(text: &str, what: For) -> Result<PathBuf, (&'static str, &'static str)> {
    let text = text.trim();
    let text = text
        .strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .unwrap_or(text);
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err((
            "Type the whole path, from the root of the disk.",
            "Saisissez le chemin entier, depuis la racine du disque.",
        ));
    }
    let there = match what {
        For::Open => path.is_file() || path.is_dir(),
        For::Folder => path.is_dir(),
        For::Save => path.file_name().is_some() && path.parent().is_some_and(Path::is_dir),
    };
    match (there, what) {
        (true, _) => Ok(path.to_path_buf()),
        (false, For::Open) => Err(("There is no such file.", "Ce fichier n'existe pas.")),
        (false, _) => Err(("There is no such folder.", "Ce dossier n'existe pas.")),
    }
}

/// Draws the question when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.typed_path.take() else {
        return;
    };
    let l = app.lang;
    let t = Tokens::get(ctx);
    let (mut open, mut close, mut ok) = (true, false, false);
    egui::Window::new(&d.title)
        .id(egui::Id::unique("bicraft-typed-path"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 520.0);
            widgets::dialog_body(ui, "bicraft-typed-path-body", |ui| {
                ui.label(l.t(
                    "This computer has no window to choose a file with (on Linux, it comes with xdg-desktop-portal or zenity). Type the path instead.",
                    "Cet ordinateur n'a pas de fenêtre pour choisir un fichier (sous Linux, elle vient avec xdg-desktop-portal ou zenity). Saisissez le chemin à la place.",
                ));
                ui.add_space(6.0);
                let name = ui.label(l.t("Path", "Chemin")).id;
                let r = ui
                    .add(
                        crate::text_box::TextEdit::singleline(&mut d.text)
                            .char_limit(4096)
                            .desired_width(f32::INFINITY),
                    )
                    .labelled_by(name);
                if std::mem::take(&mut d.fresh) {
                    r.request_focus();
                }
                if r.changed() {
                    d.problem = None;
                }
                ok = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if let Some(p) = &d.problem {
                    let r = ui.label(RichText::new(format!("⚠ {p}")).color(t.err_text));
                    crate::keyboard::live_region(ui.ctx(), r.id, p);
                }
            });
            let primary = widgets::Primary {
                label: match d.what {
                    For::Save => l.t("Save", "Enregistrer"),
                    For::Open | For::Folder => l.t("Open", "Ouvrir"),
                },
                enabled: !d.text.trim().is_empty(),
                why: l.t("Type a path first", "Saisissez d'abord un chemin"),
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
            ok |= footer.ok();
            close = footer.cancel.clicked();
        });
    if !open || close || (!ok && crate::keyboard::escape(ctx)) {
        d.answer(None);
        return;
    }
    if ok {
        match checked(&d.text, d.what) {
            Ok(path) => {
                d.answer(Some(path));
                ctx.request_repaint();
                return;
            }
            Err((en, fr)) => {
                d.problem = Some(l.t(en, fr).to_string());
                d.fresh = true;
            }
        }
    }
    *app.typed_path.borrow_mut() = Some(d);
}
