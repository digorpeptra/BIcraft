//! A Databricks result over what the workspace sends in its own answers (25 MB) comes from its cloud storage,
//! when that is allowed (docs/formats/databricks-results.md). Get data and Data source settings hold the switch
//! ([`switch`]); a refresh or a load refused for want of it asks here, and starts again once allowed.
//!
//! Role: authorize connector (ui)

use egui::RichText;
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets;

const REFRESH: &str = "model.refresh";
const CREDENTIALS: &str = "source.credentials";
/// How the engine's message about such a result goes on after the workspace's host
/// (`crates/databricks/src/api.rs`).
pub const TOO_LARGE: &str = ": the result is over the 25 MB the workspace sends in its own answers";

/// The question, while it is open.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    /// The workspace.
    pub host: String,
    again: Again,
    /// Allowed, the answer awaited.
    sent: bool,
}

/// What starts again once it is allowed.
#[derive(Debug, Clone, PartialEq)]
enum Again {
    /// `model.refresh` with these parameters.
    Refresh(Value),
    /// Get data's Load, whose dialog is open.
    Load,
    /// The preview of the query editor.
    Preview,
}

/// Whether `error`, what the query editor says of a preview, is that of a result too large.
pub fn too_large(error: &str) -> bool {
    host(error).is_some()
}

/// Opens the question for the preview of the query editor, which `error` refused.
pub fn ask_for_query(app: &mut App, error: &str) {
    if crate::ribbon::state(app, CREDENTIALS).is_ok()
        && let Some(host) = host(error)
    {
        app.cmd.large_results = Some(Ask {
            host,
            again: Again::Preview,
            sent: false,
        });
    }
}

/// The workspace the engine's message `error` names.
fn host(error: &str) -> Option<String> {
    let (before, _) = error.split_once(TOO_LARGE)?;
    let (_, host) = before.rsplit_once("Databricks ")?;
    let named = !host.is_empty() && host.len() <= 260 && !host.contains(char::is_whitespace);
    named.then(|| host.to_string())
}

/// Opens the question when `answer` is a refresh, or Get data's load, whose result was too large; false: the
/// answer is shown as any other.
pub fn refused(app: &mut App, id: &str, answer: &Result<Value, String>) -> bool {
    let Err(e) = answer else { return false };
    if crate::ribbon::state(app, CREDENTIALS).is_err() {
        return false;
    }
    let Some(host) = host(e) else { return false };
    let again = match id {
        REFRESH => {
            app.cmd.result = None;
            Again::Refresh(std::mem::take(&mut app.cmd.refreshed))
        }
        crate::get_data::LOAD => Again::Load,
        _ => return false,
    };
    app.cmd.large_results = Some(Ask {
        host,
        again,
        sent: false,
    });
    true
}

/// Whether `workspace`'s large results come through its cloud storage, as far as this window knows: what was
/// chosen here, else on for a session of this computer and off for a server's.
pub fn shown(app: &App, workspace: &str) -> bool {
    let key = workspace.trim().to_lowercase();
    let chosen = app.cmd.workspace_links.get(&key).copied();
    chosen.unwrap_or_else(|| app.local_session())
}

/// The switch of a Databricks workspace, with what it means.
pub fn switch(ui: &mut egui::Ui, on: &mut bool, l: Lang, t: &Tokens) -> egui::Response {
    let r = ui.checkbox(
        on,
        l.t(
            "Large results through the workspace's cloud storage",
            "Grands résultats par le stockage cloud de l'espace de travail",
        ),
    );
    ui.label(
        RichText::new(l.t(
            "Results over 25 MB then come from that storage, by links that hold a few minutes. Off, they are refused.",
            "Les résultats de plus de 25 Mo viennent alors de ce stockage, par des liens valables quelques minutes. Sans cela, ils sont refusés.",
        ))
        .color(t.text_dim),
    );
    r
}

/// The answer of the workspace's setting: what was refused starts again.
pub fn answer(app: &mut App, r: Result<Value, String>) {
    let Some(ask) = app.cmd.large_results.take() else {
        return;
    };
    match (r, ask.again) {
        (Err(e), Again::Refresh(_)) => {
            app.cmd.view = None;
            app.cmd.result = Some((CREDENTIALS, Some(Err(e))));
        }
        (Err(e), Again::Load) => crate::get_data::problem(app, &e),
        (Err(e), Again::Preview) => crate::pq_editor::problem(app, &e),
        (Ok(_), Again::Preview) => crate::pq_editor::refresh_preview(app),
        (Ok(_), Again::Refresh(params)) => {
            if let Some(c) = crate::registry::find(REFRESH) {
                crate::ribbon::send(app, c, params);
            }
        }
        (Ok(_), Again::Load) => crate::get_data::load(app),
    }
}

/// Draws the question when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut ask) = app.cmd.large_results.take() else {
        return;
    };
    let l = app.lang;
    let t = Tokens::get(ctx);
    let (mut open, mut close, mut allow) = (true, false, false);
    egui::Window::new(l.t("Large result", "Grand résultat"))
        .id(egui::Id::unique("bicraft-large-results"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 460.0);
            widgets::dialog_body(ui, "bicraft-large-results-body", |ui| {
                ui.label(l.t(
                    "This result is over the 25 MB that this Databricks workspace sends in its own answers:",
                    "Ce résultat dépasse les 25 Mo que cet espace de travail Databricks envoie dans ses propres réponses :",
                ));
                ui.add_space(4.0);
                ui.label(
                    RichText::new(crate::app::clip(&ask.host, 200))
                        .strong()
                        .color(t.text),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(l.t(
                        "Its rows can come from the workspace's cloud storage instead, by links that hold a few minutes. BIcraft then also connects to that storage, without your access token. Data source settings turns this off again.",
                        "Ses lignes peuvent venir du stockage cloud de l'espace de travail, par des liens valables quelques minutes. BIcraft se connecte alors aussi à ce stockage, sans votre jeton d'accès. Les paramètres de la source de données permettent de revenir en arrière.",
                    ))
                    .color(t.text_dim),
                );
            });
            let primary = widgets::Primary {
                label: l.t("Allow and start again", "Autoriser et recommencer"),
                enabled: !ask.sent,
                why: "",
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
            allow = footer.ok();
            close = footer.cancel.clicked();
        });
    if allow && !ask.sent {
        ask.sent = true;
        app.cmd.workspace_links.insert(ask.host.to_lowercase(), true);
        app.run(
            Call {
                id: CREDENTIALS,
                params: json!({"kind": "databricks", "server": ask.host, "external_links": true}),
            },
            Then::LargeResults,
        );
    }
    if ask.sent || (open && !close && !crate::keyboard::escape(ctx)) {
        app.cmd.large_results = Some(ask);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_names_its_workspace() {
        let said = |h: &str| {
            format!("table `T`: the source could not be read: Databricks {h}{TOO_LARGE}. Allow large results")
        };
        assert_eq!(
            host(&said("dbc-1.cloud.databricks.com")).as_deref(),
            Some("dbc-1.cloud.databricks.com")
        );
        assert_eq!(host(&said("a b")), None);
        assert_eq!(host("the source could not be read: Databricks h: refused"), None);
    }
}
