//! The open file changed by another program (docs/dev/several-programs.md): what the window says once the
//! changes came in beside the unsaved edits, and the dialog that asks when they could not, or when a save
//! is refused because of them. Its buttons run `file.take_changes` and `file.save`, and open Save As.
//!
//! Role: describe error (ui)

use egui::{RichText, Vec2};
use serde_json::{Value, json};

use crate::actions::Call;
use crate::app::{App, Then, clip};
use crate::backstage::{Backstage, Page, Task};
use crate::theme::Tokens;
use crate::widgets;

/// What became of a change another program made to the open file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outside {
    /// It is in the session; `edits`: beside unsaved edits.
    In { edits: bool },
    /// It cannot be brought in beside the unsaved edits, and why.
    Clash(String),
}

/// What the dialog asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    /// Why the changes could not be brought in (they were tried); `None`: a save was refused.
    pub clash: Option<String>,
    /// The file can be written over: not on a server, where another person saved it.
    pub over: bool,
}

/// How the engine's refusal of a save over a changed file begins after the file's name, and the server's.
pub const CHANGED: &str = "changed on the disk since it was opened";
pub const CONFLICT: &str = "file conflict: ";

/// How the engine's reason begins when both sides changed the same thing: one can be chosen.
const BOTH: &str = "both changed the ";

/// The question a failed `file.save` leads to, if it is one of a changed file.
pub fn refused(error: &str) -> Option<Ask> {
    let server = error.contains(CONFLICT);
    (server || error.contains(CHANGED)).then_some(Ask {
        clash: None,
        over: !server,
    })
}

/// Whether a server says, in the snapshot `snap`, that another program changed the file it has open.
pub fn told(snap: &Value) -> bool {
    snap.pointer("/view/changed_outside").and_then(Value::as_bool) == Some(true)
}

/// A server told of it ([`told`]): the changes are brought in, as the desktop app does by itself.
pub fn bring_in(app: &mut App) {
    let call = Call {
        id: "file.take_changes",
        params: json!({}),
    };
    app.run(call, Then::Outside { over: false });
}

/// The source says another program changed the file.
pub fn arrived(app: &mut App, what: Outside) {
    let l = app.lang;
    match what {
        Outside::In { edits } => {
            app.outside = None;
            app.status = if edits {
                l.t(
                    "Another program changed the file: its changes are here, beside your unsaved ones",
                    "Un autre programme a modifié le fichier : ses modifications sont ici, à côté des vôtres non enregistrées",
                )
            } else {
                l.t(
                    "Another program changed the file: it is shown as it is now",
                    "Un autre programme a modifié le fichier : il est affiché tel qu'il est maintenant",
                )
            }
            .to_string();
        }
        Outside::Clash(why) => {
            app.outside = Some(Ask {
                clash: Some(why),
                over: true,
            });
        }
    }
}

/// The answer to the dialog's "Bring in its changes".
pub fn answer(app: &mut App, over: bool, r: Result<Value, String>) {
    match r {
        Ok(v) => {
            let on = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
            arrived(
                app,
                Outside::In {
                    edits: on("dirty") || on("report_dirty"),
                },
            );
            // the refused save's message is over: it can be made again
            if let Some((_, text)) = app.failed.take_if(|f| f.0 == "file.save")
                && app.error.as_ref() == Some(&text)
            {
                app.error = None;
            }
        }
        Err(why) => {
            app.outside = Some(Ask {
                clash: Some(why),
                over,
            });
        }
    }
}

/// The dialog, over whatever is shown, once no other question is.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.confirm.is_some() || app.form.is_some() || app.palette.is_some() {
        return;
    }
    let Some(ask) = app.outside.clone() else {
        return;
    };
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let path = app.source_path();
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
    let (mut primary, mut save_as, mut over) = (false, false, false);
    // whose version of what both changed stays
    let mut keep = None;
    let mut later = crate::keyboard::escape(ctx);
    egui::Window::new(l.t(
        "The file was changed by another program",
        "Le fichier a été modifié par un autre programme",
    ))
    .id(egui::Id::unique("bicraft-other-program"))
    .collapsible(false)
    .resizable(false)
    .anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, -40.0))
    .show(ctx, |ui| {
        widgets::dialog_width(ui, 480.0);
        widgets::dialog_body(ui, "bicraft-other-program-body", |ui| {
            ui.label(crate::tr!(
                l,
                "“{name}” was saved or replaced by another program while you have unsaved changes. Nothing is lost: its changes are in the file, yours are still in this window.",
                "“{name}” a été enregistré ou remplacé par un autre programme alors que vous avez des modifications non enregistrées. Rien n'est perdu : ses modifications sont dans le fichier, les vôtres sont toujours dans cette fenêtre.",
                name = clip(&name, 80)
            ));
            ui.add_space(6.0);
            match &ask.clash {
                None => {
                    ui.label(l.t(
                        "Bring its changes in beside yours, then save again.",
                        "Intégrez ses modifications à côté des vôtres, puis enregistrez de nouveau.",
                    ));
                }
                Some(why) => {
                    ui.label(l.t(
                        "They cannot be put together, for this reason:",
                        "Elles ne peuvent pas être réunies, pour cette raison :",
                    ));
                    ui.label(RichText::new(clip(&crate::engine_words::said(l, reason(why)), 600)).color(t.text_dim));
                    if reason(why).starts_with(BOTH) {
                        ui.add_space(6.0);
                        ui.label(l.t("Of what both changed, whose version stays?", "De ce que les deux ont modifié, quelle version reste ?"));
                        ui.horizontal_wrapped(|ui| {
                            let mine = ui.button(l.t("Keep mine", "Garder les miennes")).on_hover_text(l.t(
                                "Bring in its other changes, and keep your version of what both changed",
                                "Intégrer ses autres modifications et garder votre version de ce que les deux ont modifié",
                            ));
                            let theirs = ui.button(l.t("Take theirs", "Prendre les siennes")).on_hover_text(l.t(
                                "Bring in all its changes, and lose your version of what both changed",
                                "Intégrer toutes ses modifications et perdre votre version de ce que les deux ont modifié",
                            ));
                            keep = mine.clicked().then_some("mine").or(theirs.clicked().then_some("theirs"));
                        });
                    }
                }
            }
        });
        let save_as_text = l.t("Save as…", "Enregistrer sous…");
        let label = if ask.clash.is_some() {
            save_as_text
        } else {
            l.t("Bring in its changes", "Intégrer ses modifications")
        };
        let button = widgets::Primary {
            label,
            enabled: true,
            why: "",
        };
        let footer = widgets::dialog_footer(ui, Some(button), l.t("Later", "Plus tard"), |ui| {
            if ask.clash.is_none() {
                save_as = ui.button(save_as_text).clicked();
            }
            if ask.over {
                over = ui
                    .button(l.t("Write over the file", "Écraser le fichier"))
                    .on_hover_text(l.t(
                        "Save your version: what the other program changed is lost",
                        "Enregistrer votre version : ce que l'autre programme a modifié est perdu",
                    ))
                    .clicked();
            }
        });
        primary = footer.ok();
        later |= footer.cancel.clicked();
    });
    save_as |= primary && ask.clash.is_some();
    if let Some(keep) = keep {
        let call = Call {
            id: "file.take_changes",
            params: json!({"keep": keep}),
        };
        app.run(call, Then::Outside { over: ask.over });
    } else if save_as {
        let mut b = Backstage::new(Page::Export);
        b.task = Task::SaveAs;
        app.backstage = Some(b);
    } else if primary {
        let call = Call {
            id: "file.take_changes",
            params: json!({}),
        };
        app.run(call, Then::Outside { over: ask.over });
    } else if over {
        let call = Call {
            id: "file.save",
            params: json!({"overwrite": true}),
        };
        app.run(call, Then::Nothing);
    } else if !later {
        return;
    }
    app.outside = None;
}

/// The engine's reason alone: `both changed the same thing: …`, without the file's name before it nor the
/// commands after it.
fn reason(why: &str) -> &str {
    let why = why.split_once("unsaved edits: ").map_or(why, |(_, r)| r);
    why.split_once(". Nothing was changed").map_or(why, |(r, _)| r)
}
