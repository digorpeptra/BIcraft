//! The owner's embed tokens screen (docs/dev/embedding.md, "The owner's screen", gap G162), in the
//! app connected to a BIcraft server, desktop and browser: make a token for the report open
//! (its lifetime, model roles, user name and custom data), shown once with a copy button and the
//! HTML that frames it; the tokens this server process issued, and Revoke. Offered to an owner
//! only (the snapshot's `view.embed_tokens`); the server checks every request again, so the
//! screen is never what keeps anyone out. A token is held by the open dialog alone and is gone
//! with it.
//! Role: render ui token (ui)

use egui::{RichText, Ui, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::source::{EmbedCall, Request};
use crate::theme::Tokens;
use crate::widgets::{self, Why};

/// The lifetimes offered, in seconds.
const LIFETIMES: [u64; 4] = [900, 3600, 28_800, 86_400];
/// Most tokens listed (the server lists 256 at most; a hostile answer lists no more).
const MAX_ROWS: usize = 500;

/// What an answer is to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    List,
    Issue,
    Revoke,
}

/// The dialog's state while it is open.
#[derive(Clone, Default, PartialEq)]
pub struct Dialog {
    /// The workspace file a token opens: the report shown.
    pub file: String,
    pub ttl_secs: u64,
    /// The model's roles and whether each is checked.
    pub roles: Vec<(String, bool)>,
    pub user: String,
    pub custom_data: String,
    /// The language its frame speaks; `None`: that of the reader's browser.
    pub lang: Option<Lang>,
    /// Whether the token's frame may export the page to PDF (and print it), and a visual's data.
    pub export_pdf: bool,
    pub export_data: bool,
    /// The token just made, shown until the dialog closes.
    pub made: Option<Made>,
    pub rows: Vec<Row>,
    /// The list has been answered; whether it holds every token issued; whether some site may
    /// frame the embed page; the server's time when it was listed.
    pub listed: bool,
    pub complete: bool,
    pub framed: bool,
    pub now: u64,
    /// The request waiting for its answer.
    pub waiting: Option<Step>,
    pub error: Option<String>,
}

/// A token just made: never written anywhere but here.
#[derive(Clone, PartialEq)]
pub struct Made {
    pub token: String,
    /// The HTML that frames the report with it.
    pub snippet: String,
}

impl std::fmt::Debug for Dialog {
    // never prints the token
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Dialog")
            .field("file", &self.file)
            .field("made", &self.made.as_ref().map(|_| "<set>"))
            .finish_non_exhaustive()
    }
}

/// A token the server listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub file: String,
    pub roles: Vec<String>,
    /// What its frame may export (`pdf`, `data`).
    pub exports: Vec<String>,
    pub expires_at: u64,
}

/// Whether the caller is offered the screen: the server says so to an owner of a workspace
/// with embed tokens on.
pub fn offered(app: &App) -> bool {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/view/embed_tokens"))
        .and_then(Value::as_bool)
        == Some(true)
}

/// The workspace file of the report shown (`None`: nothing saved yet).
fn file(app: &App) -> Option<String> {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/source/path"))
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
}

/// Opens the dialog on the report shown and asks for the list.
pub fn open(app: &mut App) {
    if !offered(app) {
        return;
    }
    let Some(file) = file(app) else {
        app.status = app
            .lang
            .t(
                "Save the report first: a token opens a saved file.",
                "Enregistrez d'abord le rapport : un jeton ouvre un fichier enregistré.",
            )
            .to_string();
        return;
    };
    let roles = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/roles"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|r| (r.to_string(), false))
        .collect();
    app.cmd.embed = Some(Dialog {
        file,
        ttl_secs: 3600,
        roles,
        complete: true,
        framed: true,
        ..Dialog::default()
    });
    ask(app, EmbedCall::List, Step::List);
}

fn ask(app: &mut App, call: EmbedCall, step: Step) {
    if let Some(d) = &mut app.cmd.embed {
        d.waiting = Some(step);
        d.error = None;
    }
    app.send_then(
        "embed",
        |tag| Request::EmbedTokens { tag, call },
        Then::Embed(step),
    );
}

/// The request body a filled dialog makes.
pub fn request(d: &Dialog) -> Value {
    let roles: Vec<&str> = d
        .roles
        .iter()
        .filter(|(_, on)| *on)
        .map(|(r, _)| r.as_str())
        .collect();
    let mut body = json!({"file": d.file, "ttl_secs": d.ttl_secs, "model_roles": roles});
    let exports: Vec<&str> = [(d.export_pdf, "pdf"), (d.export_data, "data")]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();
    if !exports.is_empty() {
        body["export"] = json!(exports);
    }
    if let Some(lang) = d.lang {
        body["lang"] = json!(lang.tag());
    }
    // the user name and custom data apply through roles only
    if !roles.is_empty() {
        for (key, value) in [("user", d.user.trim()), ("custom_data", d.custom_data.as_str())] {
            if !value.is_empty() {
                body[key] = json!(value);
            }
        }
    }
    body
}

/// Text inside a double-quoted HTML attribute.
fn attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// The `<iframe>` that shows the report of `file` with `token`, the embed page at `page`.
pub fn snippet(page: &str, token: &str, file: &str) -> String {
    let name = file.rsplit('/').next().unwrap_or(file);
    let title = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    format!(
        "<iframe src=\"{}#token={}\" title=\"{}\"\n        style=\"width:100%;height:640px;border:0\"\n        allow=\"clipboard-read; clipboard-write\"></iframe>",
        attr(page),
        attr(token),
        attr(title)
    )
}

/// A list row from the server's answer.
fn row(v: &Value) -> Option<Row> {
    let text = |k: &str| v.get(k).and_then(Value::as_str).map(|s| clip(s, 1024));
    Some(Row {
        id: text("id")?,
        file: text("file")?,
        roles: v
            .get("model_roles")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(64)
            .map(|r| clip(r, 256))
            .collect(),
        exports: v
            .get("export")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(8)
            .map(|x| clip(x, 16))
            .collect(),
        expires_at: v.get("expires_at").and_then(Value::as_u64)?,
    })
}

/// The server answered.
pub fn answer(app: &mut App, step: Step, result: Result<Value, String>) {
    let l = app.lang;
    let Some(d) = &mut app.cmd.embed else {
        return;
    };
    d.waiting = None;
    let v = match result {
        Ok(v) => v,
        Err(e) => {
            d.error = Some(clip(&e, 300));
            return;
        }
    };
    match step {
        Step::List => {
            d.listed = true;
            d.rows = v
                .get("tokens")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(row)
                .take(MAX_ROWS)
                .collect();
            d.complete = v.get("complete").and_then(Value::as_bool) != Some(false);
            d.framed = v
                .get("framed_by")
                .and_then(Value::as_array)
                .is_none_or(|a| !a.is_empty());
            d.now = v.get("now").and_then(Value::as_u64).unwrap_or(0);
        }
        Step::Issue => {
            let text = |k: &str| v.get(k).and_then(Value::as_str);
            let (Some(token), Some(page)) = (text("token"), text("page")) else {
                d.error = Some(
                    l.t(
                        "The server answered no token.",
                        "Le serveur n'a renvoyé aucun jeton.",
                    )
                    .to_string(),
                );
                return;
            };
            d.made = Some(Made {
                token: token.to_string(),
                snippet: snippet(page, token, &d.file),
            });
            app.status = l
                .t(
                    "Embed token made: copy it now, it is shown once.",
                    "Jeton d'intégration créé : copiez-le maintenant, il n'est affiché qu'une fois.",
                )
                .to_string();
            ask(app, EmbedCall::List, Step::List);
        }
        Step::Revoke => {
            app.status = l
                .t("Embed token revoked.", "Jeton d'intégration révoqué.")
                .to_string();
            ask(app, EmbedCall::List, Step::List);
        }
    }
}

fn lifetime(l: Lang, secs: u64) -> &'static str {
    match secs {
        900 => l.t("15 minutes", "15 minutes"),
        3600 => l.t("1 hour", "1 heure"),
        28_800 => l.t("8 hours", "8 heures"),
        _ => l.t("24 hours", "24 heures"),
    }
}

/// How long a listed token still holds, from the server's time of the list.
fn left(l: Lang, expires_at: u64, now: u64) -> String {
    let minutes = expires_at.saturating_sub(now).div_ceil(60);
    if minutes >= 120 {
        crate::tr!(
            l,
            "expires in {hours} h",
            "expire dans {hours} h",
            hours = minutes / 60
        )
    } else {
        crate::tr!(
            l,
            "expires in {minutes} min",
            "expire dans {minutes} min",
            minutes
        )
    }
}

/// The first eight characters of a token id.
fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

/// What a click asked for.
enum Act {
    Issue,
    Refresh,
    Revoke(String),
    Copy(String, bool),
    Close,
}

/// Draws the dialog when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.embed.take() else {
        return;
    };
    if d.waiting.is_some() {
        // the answer comes from the source, outside egui's events
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    let l = app.lang;
    let mut open = true;
    let mut act = None;
    egui::Window::new(l.t("Embed tokens", "Jetons d'intégration"))
        .id(egui::Id::unique("bicraft-embed-tokens"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 520.0);
            widgets::dialog_body(ui, "bicraft-embed-tokens-body", |ui| {
                body(ui, &mut d, l, &mut act)
            });
            let idle = d.waiting.is_none();
            let make = widgets::Primary {
                label: l.t("Make a token", "Créer un jeton"),
                enabled: idle,
                why: l.t("Waiting for the server…", "En attente du serveur…"),
            };
            let footer = widgets::dialog_footer(ui, Some(make), l.t("Close", "Fermer"), |_| {});
            if footer.ok() {
                act = Some(Act::Issue);
            }
            if footer.cancel.clicked() {
                act = Some(Act::Close);
            }
            if crate::keyboard::escape(ui.ctx()) {
                act = Some(Act::Close);
            }
        });
    let close = !open || matches!(act, Some(Act::Close));
    let issue = matches!(act, Some(Act::Issue)).then(|| request(&d));
    if issue.is_some() {
        d.made = None;
    }
    app.cmd.embed = (!close).then_some(d);
    match act {
        Some(Act::Issue) => {
            if let Some(r) = issue {
                ask(app, EmbedCall::Issue(r), Step::Issue);
            }
        }
        Some(Act::Refresh) => ask(app, EmbedCall::List, Step::List),
        Some(Act::Revoke(id)) => ask(app, EmbedCall::Revoke(id), Step::Revoke),
        Some(Act::Copy(text, is_token)) => {
            ctx.copy_text(text);
            app.status = if is_token {
                l.t("Token copied.", "Jeton copié.")
            } else {
                l.t("HTML copied.", "HTML copié.")
            }
            .to_string();
        }
        Some(Act::Close) | None => {}
    }
}

fn body(ui: &mut Ui, d: &mut Dialog, l: Lang, act: &mut Option<Act>) {
    let t = Tokens::get(ui.ctx());
    ui.label(
        l.t("Report: {}", "Rapport : {}")
            .replace("{}", &clip(&d.file, 80)),
    );
    ui.label(
        RichText::new(l.t(
            "A token opens the saved file, view only, in a frame of an allowed site.",
            "Un jeton ouvre le fichier enregistré, en lecture seule, dans un cadre d'un site autorisé.",
        ))
        .color(t.text_dim),
    );
    if !d.framed {
        ui.label(l.t(
            "⚠ No site may frame this server's embed page yet (--embed-origin).",
            "⚠ Aucun site ne peut encore encadrer la page d'intégration de ce serveur (--embed-origin).",
        ));
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let label = ui.label(l.t("Lifetime", "Durée de vie"));
        egui::ComboBox::from_id_salt("bicraft-embed-lifetime")
            .selected_text(lifetime(l, d.ttl_secs))
            .show_ui(ui, |ui| {
                for s in LIFETIMES {
                    ui.selectable_value(&mut d.ttl_secs, s, lifetime(l, s));
                }
            })
            .response
            .labelled_by(label.id);
    });
    ui.horizontal(|ui| {
        let label = ui.label(l.t("Language", "Langue"));
        let of_reader = l.t("The reader's browser's", "Celle du navigateur du lecteur");
        egui::ComboBox::from_id_salt("bicraft-embed-language")
            .selected_text(d.lang.map_or(of_reader, Lang::name))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut d.lang, None, of_reader);
                for lang in Lang::all() {
                    ui.selectable_value(&mut d.lang, Some(lang), lang.name());
                }
            })
            .response
            .labelled_by(label.id);
    });
    if d.roles.is_empty() {
        ui.label(
            RichText::new(l.t(
                "This model has no roles: the report is shown unfiltered.",
                "Ce modèle n'a aucun rôle : le rapport est affiché sans filtre.",
            ))
            .color(t.text_dim),
        );
    } else {
        ui.label(l.t(
            "Model roles (none: the report unfiltered)",
            "Rôles du modèle (aucun : rapport sans filtre)",
        ));
        egui::ScrollArea::vertical()
            .max_height(120.0)
            .id_salt("bicraft-embed-roles")
            .show(ui, |ui| {
                for (name, on) in &mut d.roles {
                    ui.checkbox(on, name.as_str());
                }
            });
    }
    let through_roles = d.roles.iter().any(|(_, on)| *on);
    for (text, value, limit) in [
        (l.t("User name", "Nom d'utilisateur"), &mut d.user, 256),
        (
            l.t("Custom data", "Données personnalisées"),
            &mut d.custom_data,
            1024,
        ),
    ] {
        ui.horizontal(|ui| {
            let label = ui.label(text);
            ui.add_enabled(
                through_roles,
                crate::text_box::TextEdit::singleline(value)
                    .char_limit(limit)
                    .desired_width(300.0),
            )
            .labelled_by(label.id)
            .why(
                through_roles,
                l.t("Tick a role first.", "Cochez d'abord un rôle."),
            );
        });
    }
    // off unless checked: the server refuses what the token does not allow
    ui.checkbox(
        &mut d.export_pdf,
        l.t(
            "Allow export to PDF and Print",
            "Autoriser l'export en PDF et l'impression",
        ),
    );
    ui.checkbox(
        &mut d.export_data,
        l.t(
            "Allow export of a visual's data",
            "Autoriser l'export des données d'un visuel",
        ),
    );
    if let Some(e) = &d.error {
        ui.label(RichText::new(format!("✕ {e}")).color(t.text));
    }
    if let Some(made) = &d.made {
        ui.add_space(8.0);
        for (text, value, rows, copy, is_token) in [
            (
                l.t("Token (shown once)", "Jeton (affiché une seule fois)"),
                &made.token,
                2,
                l.t("Copy token", "Copier le jeton"),
                true,
            ),
            (
                l.t("HTML for your page", "HTML pour votre page"),
                &made.snippet,
                4,
                l.t("Copy HTML", "Copier le HTML"),
                false,
            ),
        ] {
            let label = ui.label(text);
            // read-only: the text is selected and copied, never typed over
            ui.add(
                crate::text_box::TextEdit::multiline(&mut value.as_str())
                    .desired_rows(rows)
                    .desired_width(f32::INFINITY)
                    .font(egui::TextStyle::Monospace),
            )
            .labelled_by(label.id);
            if ui.button(copy).clicked() {
                *act = Some(Act::Copy(value.clone(), is_token));
            }
        }
    }
    ui.add_space(8.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(l.t("Tokens issued by this server", "Jetons émis par ce serveur"));
        if ui.button(l.t("Refresh", "Actualiser")).clicked() {
            *act = Some(Act::Refresh);
        }
    });
    if !d.complete {
        ui.label(l.t(
            "Only some of the tokens are listed.",
            "Seule une partie des jetons est listée.",
        ));
    }
    if d.listed && d.rows.is_empty() {
        ui.label(RichText::new(l.t("No token is valid.", "Aucun jeton n'est valide.")).color(t.text_dim));
    }
    for r in &d.rows {
        ui.horizontal(|ui| {
            let b = ui.button(l.t("Revoke", "Révoquer"));
            // each button says which token it ends
            let name = crate::tr!(l, "Revoke {token}", "Révoquer {token}", token = short(&r.id));
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
            if b.clicked() {
                *act = Some(Act::Revoke(r.id.clone()));
            }
            let roles = if r.roles.is_empty() {
                l.t("no role", "aucun rôle").to_string()
            } else {
                r.roles.join(", ")
            };
            let mut text = format!(
                "{} · {} · {} · {}",
                short(&r.id),
                clip(&r.file, 60),
                clip(&roles, 60),
                left(l, r.expires_at, d.now)
            );
            for x in &r.exports {
                text.push_str(" · ");
                text.push_str(match x.as_str() {
                    "pdf" => l.t("exports PDF", "exporte en PDF"),
                    _ => l.t("exports data", "exporte les données"),
                });
            }
            ui.add(egui::Label::new(text).wrap());
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_names_roles_and_gives_identity_only_through_them() {
        let mut d = Dialog {
            file: "reports/sales.pbip".into(),
            ttl_secs: 900,
            roles: vec![("East".into(), false), ("West".into(), false)],
            user: " ana@example.com ".into(),
            custom_data: "t1".into(),
            ..Dialog::default()
        };
        assert_eq!(
            request(&d),
            json!({"file": "reports/sales.pbip", "ttl_secs": 900, "model_roles": []})
        );
        d.roles[1].1 = true;
        assert_eq!(
            request(&d),
            json!({"file": "reports/sales.pbip", "ttl_secs": 900, "model_roles": ["West"],
                   "user": "ana@example.com", "custom_data": "t1"})
        );
        // an export is asked for only when its box is checked
        d.export_data = true;
        assert_eq!(request(&d)["export"], json!(["data"]));
        d.export_pdf = true;
        assert_eq!(request(&d)["export"], json!(["pdf", "data"]));
        // no language asked for: the reader's browser's
        assert!(request(&d).get("lang").is_none());
        d.lang = Some(Lang::Fr);
        assert_eq!(request(&d)["lang"], json!("fr"));
    }

    /// The HTML stays one `<iframe>` whatever the file is named.
    #[test]
    fn the_snippet_escapes_what_it_holds() {
        let s = snippet(
            "https://bi.example.com/w/a/view/embed/",
            "bce_a.b",
            "x/\"><script>.pbip",
        );
        assert!(
            s.contains("src=\"https://bi.example.com/w/a/view/embed/#token=bce_a.b\""),
            "{s}"
        );
        assert!(s.contains("title=\"&quot;&gt;&lt;script&gt;\""), "{s}");
        assert!(!s.contains("<script"), "{s}");
    }
}
