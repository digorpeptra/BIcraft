//! View as (Power BI Desktop's Modeling › View as): the dialog (None, Other user and its name,
//! a check box per role of the model, OK) and, while it is on, the banner "Now viewing as: …"
//! with Stop viewing. Both run `view.interact {action: "view_as"}`: view state, so the model,
//! the report, the revision and the files never change; the engine applies the roles' row
//! filters to every evaluation (`docs/dev/view-snapshot.md`, "View as"). On a server each viewer has
//! its own View as, which only narrows what that viewer already reads.
//!
//! A reader whose server grant names model roles (`view.model_roles`, docs/server/auth.md "Model
//! roles") sees a second banner, [`served_banner`]: the report is shown under the roles the
//! server applies, with nothing that turns them off.

use egui::{RichText, Ui, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// The engine command the dialog and the banner run.
pub const COMMAND: &str = "view.interact";
/// Longest "Other user" name the engine takes.
const MAX_USER: usize = 256;

/// The dialog's state while it is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Dialog {
    /// "None": stop viewing as anyone.
    pub none: bool,
    /// "Other user", and the name typed.
    pub other: bool,
    pub user: String,
    /// The model's roles and whether each is checked.
    pub roles: Vec<(String, bool)>,
}

/// The View as state the snapshot shows: (roles, user); `None` when off.
pub fn current(app: &App) -> Option<(Vec<String>, Option<String>)> {
    let v = app.loaded.as_ref()?.snap.pointer("/interaction/view_as")?;
    if v.is_null() {
        return None;
    }
    let roles = v
        .get("roles")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let user = v.get("user").and_then(Value::as_str).map(str::to_string);
    Some((roles, user))
}

/// The model's role names from the snapshot.
fn model_roles(app: &App) -> Vec<String> {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/roles"))
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

/// Opens the dialog on the current state.
pub fn open(app: &mut App) {
    let now = current(app);
    let (on, user) = match &now {
        Some((roles, user)) => (roles.clone(), user.clone()),
        None => (Vec::new(), None),
    };
    app.cmd.view_as = Some(Dialog {
        none: now.is_none(),
        other: user.is_some(),
        user: user.unwrap_or_default(),
        roles: model_roles(app)
            .into_iter()
            .map(|r| {
                let checked = on.iter().any(|x| x.eq_ignore_ascii_case(&r));
                (r, checked)
            })
            .collect(),
    });
}

/// The `view.interact` parameters of the dialog's choice.
pub fn action(d: &Dialog) -> Value {
    let roles: Vec<&str> = d
        .roles
        .iter()
        .filter(|(_, on)| *on)
        .map(|(r, _)| r.as_str())
        .collect();
    let user = d.user.trim();
    if d.none || (roles.is_empty() && (!d.other || user.is_empty())) {
        return json!({"action": "view_as", "roles": null});
    }
    json!({
        "action": "view_as",
        "roles": roles,
        "user": if d.other && !user.is_empty() { Value::from(user) } else { Value::Null },
    })
}

/// Whether View as can be chosen now, or why not. A reader's View as is a reader action, like a
/// slicer click (the server runs it on the reader's own view): the command's needs apply, not
/// the reader's refusal of edits.
pub fn state(app: &App) -> Result<(), String> {
    if app.shell.view_only {
        return Err(crate::follow::reason(app.lang).to_string());
    }
    crate::registry::enabled(
        COMMAND,
        crate::registry::Context {
            snap: app.loaded.as_ref().map(|x| x.snap.as_ref()),
            open: app.has_doc(),
            reader: false,
        },
    )
    .map_err(|why| crate::registry::reason_text(&why, app.lang))
}

/// The Modeling tab's View as button (Security, beside Manage roles).
pub fn ribbon(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let st = state(app);
    let on = current(app).is_some();
    let r = widgets::toggle_button(
        ui,
        Icon::Lock,
        l.t("View as", "Afficher en tant que"),
        st.is_ok(),
        on,
        true,
    );
    let tip = match &st {
        Ok(()) => l
            .t(
                "See the report as the members of roles see it (row-level security)",
                "Voir le rapport comme le voient les membres de rôles (sécurité au niveau des lignes)",
            )
            .to_string(),
        Err(why) => why.clone(),
    };
    if r.on_hover_text(tip).clicked() && st.is_ok() {
        open(app);
    }
}

/// Draws the dialog when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.view_as.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    egui::Window::new(l.t("View as roles", "Afficher en tant que rôles"))
        .id(egui::Id::unique("bicraft-view-as"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 360.0);
            widgets::dialog_body(ui, "bicraft-view-as-body", |ui| body(ui, &mut d, l));
            let primary = widgets::Primary {
                label: l.t("OK", "OK"),
                enabled: true,
                why: "",
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
            if footer.ok() {
                app.interact(action(&d));
                close = true;
            }
            close |= footer.cancel.clicked();
            if crate::keyboard::escape(ui.ctx()) {
                close = true;
            }
        });
    app.cmd.view_as = (open && !close).then_some(d);
}

/// The dialog's controls.
fn body(ui: &mut Ui, d: &mut Dialog, l: Lang) {
    let t = Tokens::get(ui.ctx());
    ui.label(l.t(
        "See the report as the members of these roles see it:",
        "Voir le rapport comme le voient les membres de ces rôles :",
    ));
    ui.add_space(6.0);
    if ui.checkbox(&mut d.none, l.t("None", "Aucun")).changed() && d.none {
        d.other = false;
        for (_, on) in &mut d.roles {
            *on = false;
        }
    }
    if ui
        .checkbox(&mut d.other, l.t("Other user", "Autre utilisateur"))
        .changed()
        && d.other
    {
        d.none = false;
    }
    // the name under its label (the French label is long)
    ui.indent("bicraft-view-as-user", |ui| {
        let name = l.t("User name or email", "Nom ou adresse e-mail de l'utilisateur");
        let label = ui.label(RichText::new(name).color(t.text_dim));
        let r = ui.add_enabled(
            d.other,
            crate::text_box::TextEdit::singleline(&mut d.user)
                .char_limit(MAX_USER)
                .hint_text("user@contoso.com")
                .desired_width(300.0),
        );
        r.labelled_by(label.id).why(
            d.other,
            l.t("Tick Other user first.", "Cochez d'abord Autre utilisateur."),
        );
    });
    ui.add_space(4.0);
    if d.roles.is_empty() {
        ui.label(
            RichText::new(l.t(
                "This model has no roles: create one with New role.",
                "Ce modèle n'a aucun rôle : créez-en un avec Nouveau rôle.",
            ))
            .color(t.text_dim),
        );
    }
    egui::ScrollArea::vertical()
        .max_height(240.0)
        .id_salt("bicraft-view-as-roles")
        .show(ui, |ui| {
            for (name, on) in &mut d.roles {
                if ui.checkbox(on, name.as_str()).changed() && *on {
                    d.none = false;
                }
            }
        });
}

/// The banner over the views while View as is on: who the report is seen as, and Stop viewing.
pub fn banner(app: &mut App, ui: &mut Ui) {
    let Some((roles, user)) = current(app) else {
        return;
    };
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let mut who = roles.join(", ");
    if let Some(u) = user {
        if who.is_empty() {
            who = u;
        } else {
            who = format!("{who} ({u})");
        }
    }
    let mut stop = false;
    egui::Panel::top("bicraft-view-as-banner")
        .frame(
            egui::Frame::NONE
                .fill(t.band())
                .inner_margin(egui::Margin::symmetric(12, 6)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
                icons::paint(ui.painter(), r, Icon::Lock, t.text, false);
                ui.label(
                    RichText::new(crate::tr!(
                        l,
                        "Now viewing as: {who}",
                        "Affichage en tant que : {who}",
                        who = crate::app::clip(&who, 120)
                    ))
                    .font(theme::bold(13.0))
                    .color(t.text),
                );
                ui.add_space(12.0);
                if ui.button(l.t("Stop viewing", "Arrêter l'affichage")).clicked() {
                    stop = true;
                }
            });
        });
    if stop {
        app.interact(json!({"action": "view_as", "roles": null}));
    }
}

/// How many model roles the server applies to this reader (`view.model_roles`; 0 for an editor,
/// or outside a server).
pub fn served_roles(app: &App) -> usize {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/view/model_roles"))
        .and_then(Value::as_array)
        .map_or(0, |a| a.iter().filter(|v| v.is_string()).count())
}

/// The served-roles banner's words: a count, not the names, as the reader's model part lists no
/// role (docs/server/auth.md, "Model roles").
pub fn served_text(l: Lang, n: usize) -> String {
    crate::tr!(
        l,
        "Model roles applied by the server: {n}. The report shows only what they allow; they cannot be turned off.",
        "Rôles du modèle appliqués par le serveur : {n}. Le rapport ne montre que ce qu'ils autorisent ; ils ne peuvent pas être désactivés.",
        n
    )
}

/// Whether the server's model roles cannot be applied to this reader (`view.roles_refused`): it
/// sends no page then.
fn served_refused(app: &App) -> bool {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/view/roles_refused"))
        .is_some_and(Value::is_string)
}

/// The banner's words when nothing can be shown to this reader.
pub fn refused_text(l: Lang) -> String {
    crate::tr!(
        l,
        "The model roles the server applies to you cannot be applied to this report, so nothing is shown. Ask the owner of the report.",
        "Les rôles du modèle que le serveur vous applique ne peuvent pas être appliqués à ce rapport : rien n'est affiché. Adressez-vous au propriétaire du rapport."
    )
}

/// The banner over the views while the server applies model roles to this reader: an icon and
/// words, keyboard reachable, announced once through the status bar's live region.
pub fn served_banner(app: &mut App, ui: &mut Ui) {
    let said = egui::Id::unique("bicraft-served-roles-said");
    let n = served_roles(app);
    if n == 0 {
        ui.data_mut(|d| d.remove::<String>(said));
        return;
    }
    let text = if served_refused(app) {
        refused_text(app.lang)
    } else {
        served_text(app.lang, n)
    };
    if ui.data(|d| d.get_temp::<String>(said)).as_deref() != Some(text.as_str()) {
        ui.data_mut(|d| d.insert_temp(said, text.clone()));
        app.status = text.clone();
    }
    let t = Tokens::of(app.prefs.theme);
    egui::Panel::top("bicraft-served-roles-banner")
        .frame(
            egui::Frame::NONE
                .fill(t.band())
                .inner_margin(egui::Margin::symmetric(12, 6)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), egui::Sense::hover());
                icons::paint(ui.painter(), r, Icon::Lock, t.text, false);
                let r = ui.add(
                    egui::Label::new(RichText::new(&text).font(theme::bold(13.0)).color(t.text))
                        .wrap()
                        .sense(egui::Sense::focusable_noninteractive()),
                );
                if r.has_focus() {
                    ui.painter().rect_stroke(
                        r.rect.expand(2.0),
                        egui::CornerRadius::same(2),
                        egui::Stroke::new(2.0, t.focus),
                        egui::StrokeKind::Outside,
                    );
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog(roles: &[(&str, bool)], other: bool, user: &str) -> Dialog {
        Dialog {
            none: false,
            other,
            user: user.into(),
            roles: roles.iter().map(|(r, on)| ((*r).to_string(), *on)).collect(),
        }
    }

    #[test]
    fn the_action_follows_the_choice() {
        let d = dialog(&[("East", true), ("West", false)], false, "");
        assert_eq!(
            action(&d),
            json!({"action": "view_as", "roles": ["East"], "user": null})
        );
        let d = dialog(&[("East", true)], true, " bob@x ");
        assert_eq!(
            action(&d),
            json!({"action": "view_as", "roles": ["East"], "user": "bob@x"})
        );
        // nothing chosen, or None: stop viewing
        let d = dialog(&[("East", false)], true, "");
        assert_eq!(action(&d), json!({"action": "view_as", "roles": null}));
        let mut d = dialog(&[("East", true)], true, "bob@x");
        d.none = true;
        assert_eq!(action(&d), json!({"action": "view_as", "roles": null}));
        // Other user alone
        let d = dialog(&[("East", false)], true, "bob@x");
        assert_eq!(
            action(&d),
            json!({"action": "view_as", "roles": [], "user": "bob@x"})
        );
    }
}
