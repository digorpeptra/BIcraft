//! File › Options › Global › Kept on this computer: what BIcraft keeps for this user between two sessions
//! (`crates/engine/src/kept_here.rs`), each kind with what it is for, the room it takes, whether it is kept and a
//! button that removes it, and the most they take together. One command, `view.kept`: OK runs it with the
//! choices, the buttons at once.
//!
//! Role: render dialog (ui)

use egui::{Id, Response, RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::backstage::fmt_bytes;
use crate::i18n::Lang;
use crate::theme::{self, Tokens};

/// The command, for all of them.
pub const KEPT: &str = "view.kept";
/// The limits offered, in GB.
const LIMITS_GB: [u64; 8] = [1, 2, 4, 8, 16, 32, 64, 128];
const MB_IN_GB: u64 = 1024;

/// What the command last said.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Kept {
    /// Not asked, or it could not be.
    #[default]
    Unknown,
    Asked,
    Said(Value),
    Failed(String),
}

fn call(app: &mut App, params: Value) {
    app.run(Call { id: KEPT, params }, Then::Kept);
}

/// Asks what is kept, as the dialog opens.
pub fn ask(app: &mut App) {
    app.cmd.kept = Kept::Unknown;
    if crate::ribbon::state(app, KEPT).is_ok() {
        app.cmd.kept = Kept::Asked;
        call(app, json!({}));
    }
}

/// The command's answer.
pub fn answer(app: &mut App, r: Result<Value, String>) {
    app.cmd.kept = match r {
        Ok(v) => Kept::Said(v),
        Err(e) => Kept::Failed(clip(&e, 600)),
    };
}

fn said(app: &App) -> Option<&Value> {
    match &app.cmd.kept {
        Kept::Said(v) => Some(v),
        _ => None,
    }
}

fn kind<'a>(app: &'a App, id: &str) -> Option<&'a Value> {
    let kinds = said(app)?.get("kinds")?.as_array()?;
    kinds
        .iter()
        .find(|k| k.get("kind").and_then(Value::as_str) == Some(id))
}

/// Whether `id` is kept.
pub fn keeps(app: &App, id: &str) -> Option<Value> {
    kind(app, id)?.get("keep").cloned()
}

/// The limit, in MB.
pub fn limit(app: &App) -> Option<Value> {
    said(app)?.get("limit_mb").cloned()
}

fn number(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

/// Why `id` cannot be kept, whatever is chosen here.
pub fn refusal(app: &App, id: &str) -> Result<(), String> {
    let l = app.lang;
    let why = match kind(app, id)
        .and_then(|k| k.get("why_not"))
        .and_then(Value::as_str)
    {
        None | Some("setting") => return Ok(()),
        Some("portable") => l.t(
            "a portable copy keeps nothing on the computer",
            "une copie portable ne garde rien sur l'ordinateur",
        ),
        Some("variable") => l.t(
            "an environment variable turns it off",
            "une variable d'environnement le désactive",
        ),
        Some("git") => l.t(
            "this user's cache folder is in a Git repository",
            "le dossier de cache de cet utilisateur est dans un dépôt Git",
        ),
        Some(_) => l.t(
            "this user has no cache folder",
            "cet utilisateur n'a pas de dossier de cache",
        ),
    };
    Err(why.to_string())
}

/// Why the limit cannot be changed here.
pub fn limit_refusal(app: &App) -> Result<(), String> {
    match said(app).and_then(|v| v.get("limit_by")).and_then(Value::as_str) {
        Some("variable") => Err(app
            .lang
            .t(
                "an environment variable sets it",
                "une variable d'environnement le fixe",
            )
            .to_string()),
        _ => Ok(()),
    }
}

/// What the page says while it has no list to show.
pub fn missing(app: &App) -> Option<String> {
    let l = app.lang;
    match &app.cmd.kept {
        Kept::Said(_) => None,
        Kept::Asked => Some(l.t("Reading…", "Lecture…").into()),
        Kept::Failed(e) => Some(crate::engine_words::said(l, e).into_owned()),
        Kept::Unknown if !app.has_doc() && !app.runs_alone(KEPT) => Some(
            l.t(
                "Open a file to see what is kept.",
                "Ouvrez un fichier pour voir ce qui est gardé.",
            )
            .into(),
        ),
        Kept::Unknown => crate::ribbon::state(app, KEPT)
            .err()
            .map(|e| crate::tr!(l, "Unavailable: {error}", "Indisponible : {error}", error = e)),
    }
}

/// "1.2 GB, 3 files".
fn size(l: Lang, v: &Value) -> String {
    let (files, bytes) = (number(v, "files"), number(v, "bytes"));
    if files == 0 {
        return l.t("Nothing kept", "Rien de gardé").into();
    }
    let size = fmt_bytes(bytes, l);
    crate::trn!(
        l,
        files,
        ["{size}, {n} file", "{size}, {n} files"],
        ["{size}, {n} fichier", "{size}, {n} fichiers"],
        size
    )
}

/// The room kind `id` takes, and the button that removes it; `label`: its name.
pub fn room(app: &mut App, ui: &mut Ui, id: &'static str, label: &str) {
    let l = app.lang;
    let Some(k) = kind(app, id).cloned() else { return };
    ui.horizontal(|ui| {
        said_live(app, ui, id, &size(l, &k));
        let word = l.t("Remove", "Supprimer");
        let name = crate::tr!(l, "Remove: {label}", "Supprimer : {label}", label);
        remove(app, ui, word, &name, json!({"kind": id, "forget": true}));
    });
}

/// The room they take together, and the button that removes them all.
pub fn all(app: &mut App, ui: &mut Ui, label: &str) -> Option<Response> {
    let v = said(app)?.clone();
    let l = app.lang;
    let row = ui.horizontal(|ui| {
        said_live(app, ui, "all", &size(l, &v));
        remove(app, ui, label, label, json!({"forget": true}))
    });
    Some(row.inner)
}

/// What else is on the disk, with where it is removed: a line each.
pub fn elsewhere(app: &App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let list = said(app)
        .and_then(|v| v.get("elsewhere"))
        .and_then(Value::as_array);
    let Some(list) = list.filter(|x| !x.is_empty()) else {
        return;
    };
    ui.add_space(8.0);
    ui.label(
        RichText::new(l.t("Kept elsewhere", "Gardé ailleurs"))
            .font(theme::bold(13.0))
            .color(t.text),
    );
    for x in list {
        let (name, how) = match x.get("what").and_then(Value::as_str) {
            Some("unsaved_edits") => (
                l.t("Unsaved edits", "Modifications non enregistrées"),
                l.t(
                    "They are offered when their file opens.",
                    "Elles sont proposées à l'ouverture de leur fichier.",
                ),
            ),
            Some("project_rows") => (
                l.t("Rows of the open project", "Lignes du projet ouvert"),
                l.t(
                    "The command “Remove the kept data” removes them.",
                    "La commande « Supprimer les données gardées » les supprime.",
                ),
            ),
            Some("sign_ins") => (
                l.t("Sign-ins", "Connexions"),
                l.t(
                    "Sign out of a source in Data source settings.",
                    "Déconnectez-vous d'une source dans Paramètres de source de données.",
                ),
            ),
            _ => continue,
        };
        let room = match (x.get("bytes"), x.get("files").and_then(Value::as_u64)) {
            (Some(_), _) => size(l, x),
            (None, Some(0)) => l.t("None", "Aucune").to_string(),
            (None, Some(n)) => n.to_string(),
            (None, None) => l
                .t("kept by this computer", "gardées par cet ordinateur")
                .to_string(),
        };
        ui.label(
            RichText::new(crate::tr!(
                l,
                "{name}: {room}. {how}",
                "{name} : {room}. {how}",
                name,
                room,
                how
            ))
            .font(theme::font(12.0))
            .color(t.text_dim),
        );
    }
}

/// A size, read out when it changes.
fn said_live(app: &App, ui: &mut Ui, id: &str, text: &str) {
    let t = Tokens::of(app.prefs.theme);
    ui.push_id(("bicraft-kept-size", id), |ui| {
        let r = ui.label(RichText::new(text).font(theme::font(12.0)).color(t.text_dim));
        crate::keyboard::live_region(ui.ctx(), r.id, text);
    });
}

/// (Open even when nothing is kept: the button pressed with the keyboard keeps the focus.)
fn remove(app: &mut App, ui: &mut Ui, word: &str, name: &str, params: Value) -> Response {
    let l = app.lang;
    let can = crate::ribbon::state(app, KEPT);
    let r = ui
        .push_id(("bicraft-kept-remove", name), |ui| {
            ui.add_enabled(can.is_ok(), egui::Button::new(word))
        })
        .inner;
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can.is_ok(), name));
    let r = crate::panes::reason(r, l, &can);
    if r.clicked() {
        call(app, params);
    }
    r
}

fn gb(l: Lang, mb: u64) -> String {
    fmt_bytes(mb.saturating_mul(1 << 20), l)
        .replace(".0", "")
        .replace(",0", "")
}

/// The list of limits; what was picked, in MB.
pub fn limits(
    ui: &mut Ui,
    l: Lang,
    t: &Tokens,
    label: &str,
    now: u64,
    enabled: bool,
) -> (Response, Option<u64>) {
    let mut picked = None;
    let r = ui
        .horizontal(|ui| {
            let name = ui.label(RichText::new(label).color(t.text));
            ui.add_enabled_ui(enabled, |ui| {
                egui::ComboBox::from_id_salt(Id::unique("bicraft-kept-limit"))
                    .selected_text(gb(l, now))
                    .width(96.0)
                    .show_ui(ui, |ui| {
                        for mb in LIMITS_GB.map(|g| g.saturating_mul(MB_IN_GB)) {
                            if ui.selectable_label(mb == now, gb(l, mb)).clicked() && mb != now {
                                picked = Some(mb);
                            }
                        }
                    })
                    .response
                    .labelled_by(name.id)
            })
            .inner
        })
        .inner;
    (r, picked)
}
