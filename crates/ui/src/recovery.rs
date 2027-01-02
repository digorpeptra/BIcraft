//! Auto-recovery and autosave in the window (docs/dev/recovery.md): the prompt shown when the open
//! file has unsaved edits a crash, a closed tab or a dropped server view left (`recovery.apply`
//! or `recovery.discard`), the File view's list of recoverable files, the status bar's hint, and
//! "Save automatically" for PBIP projects. Everything runs through the engine's `recovery.*` and
//! `file.save` commands; the window keeps view state only (what was answered, the autosave clock).

use std::collections::HashSet;
use std::path::Path;

use egui::{Color32, RichText, Ui, Vec2};
use serde_json::{Value, json};

use crate::actions::Call;
use crate::app::{App, Then, clip};
use crate::backstage::fmt_date;
use crate::i18n::Lang;
use crate::prefs::{AUTOSAVE_EVERY_SECS, AUTOSAVE_IDLE_SECS, AUTOSAVE_MAX_SECS, AUTOSAVE_MIN_SECS, Autosave};
use crate::source::Origin;
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// Seconds between two reads of the recovery folder for the File view.
const LIST_EVERY_SECS: f64 = 5.0;
/// Shortest time between two automatic saves (a failing save is not retried at once).
const MIN_GAP_SECS: f64 = 5.0;
/// Rows of the File view's list.
const MAX_ROWS: usize = 8;

/// The window's recovery state.
#[derive(Default)]
pub struct RecoveryUi {
    /// Journals answered in the prompt (Recover, Discard or Later), as [`asked`] names them: not asked again here.
    pub seen: HashSet<String>,
    /// The recoverable journals for the File view, and when they were read (egui time); the
    /// revision of the session they were asked from.
    pub all: Option<Vec<Value>>,
    read_at: Option<f64>,
    asked_rev: Option<u64>,
    /// Automatic saves done, every document together (tests, the status line).
    pub saves: u64,
}

/// One document's autosave clock (each open document has its own, swapped in with it): the
/// revision seen and when it changed, since when the file has unsaved edits, the last automatic
/// save, a save in flight.
#[derive(Default)]
pub struct Clock {
    rev: Option<u64>,
    changed_at: f64,
    dirty_since: Option<f64>,
    saved_at: f64,
    pending: bool,
}

fn call(id: &'static str, params: Value) -> Call {
    Call { id, params }
}

/// The active document's snapshot, if any.
fn snap(app: &App) -> Option<&Value> {
    app.loaded.as_ref().map(|l| l.snap.as_ref())
}

/// The snapshot's offers for the open file.
pub fn offers(app: &App) -> Vec<Value> {
    snap(app)
        .and_then(|s| s.pointer("/recovery/offers"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn edits_text(l: Lang, n: u64) -> String {
    crate::trn!(
        l,
        n,
        ["{n} edit", "{n} edits"],
        ["{n} modification", "{n} modifications"]
    )
}

/// `12 edits · 2026-11-05`, plus "and a recovery copy".
fn offer_detail(l: Lang, o: &Value) -> String {
    let n = o.get("edits").and_then(Value::as_u64).unwrap_or(0);
    let at = o.get("at_ms").and_then(Value::as_u64).unwrap_or(0) / 1000;
    let copy = o.get("copy").and_then(Value::as_bool) == Some(true);
    let s = match (n, copy) {
        (0, true) => l.t("a recovery copy", "une copie de récupération").to_string(),
        (_, true) => crate::tr!(
            l,
            "{edits} after a recovery copy",
            "{edits} après une copie de récupération",
            edits = edits_text(l, n)
        ),
        (_, false) => edits_text(l, n),
    };
    format!("{s} · {}", fmt_date(at))
}

/// The edit a recovery stopped at, and why it was refused.
fn refused_edit(o: &Value) -> Option<(String, String)> {
    let of = |k: &str| {
        let text = o.get("stopped").and_then(|s| s.get(k)).and_then(Value::as_str);
        text.map(str::to_string)
    };
    Some((of("command")?, of("error").unwrap_or_default()))
}

/// What the prompt asks of an offer: again, of one that stopped further on.
fn asked(o: &Value) -> String {
    let id = o.get("id").and_then(Value::as_str).unwrap_or("");
    match refused_edit(o) {
        Some(_) => format!("{id}/{}", o.get("edits").and_then(Value::as_u64).unwrap_or(0)),
        None => id.to_string(),
    }
}

/// Why an offer cannot be (or can only partly be) recovered, in the window's language.
fn offer_note(l: Lang, o: &Value) -> Option<&'static str> {
    let copy = o.get("copy").and_then(Value::as_bool) == Some(true);
    match o.get("base").and_then(Value::as_str) {
        Some("same") => None,
        Some("changed") if copy && o.get("merges").and_then(Value::as_bool) == Some(true) => Some(l.t(
            "The file changed since these edits were made: they will come beside what changed in it.",
            "Le fichier a changé depuis ces modifications : elles viendront à côté de ce qui y a changé.",
        )),
        Some("changed") if copy => Some(l.t(
            "The file changed since these edits were made: recovering replaces its model and report with the recovery copy.",
            "Le fichier a changé depuis ces modifications : la récupération remplace son modèle et son rapport par la copie de récupération.",
        )),
        Some("changed") => Some(l.t(
            "The file changed since these edits were made: they will be made again on it as it is now, one by one, up to the first that no longer applies.",
            "Le fichier a changé depuis ces modifications : elles seront refaites une par une sur le fichier tel qu'il est maintenant, jusqu'à la première qui ne s'applique plus.",
        )),
        _ => Some(l.t("The file is gone.", "Le fichier n'existe plus.")),
    }
}

/// What a recovered session cannot get back: the data folder or cache file its edits read is
/// gone (the offer's `data_missing`).
fn data_note(l: Lang, o: &Value) -> Option<&'static str> {
    let missing = o.get("data_missing").and_then(Value::as_array)?;
    let has = |k: &str| missing.iter().any(|m| m.as_str() == Some(k));
    match (has("data_root"), has("cache_abf")) {
        (false, false) => None,
        (true, false) => Some(l.t(
            "The data folder these edits read files from is gone: tables reading it will show no data.",
            "Le dossier de données que lisaient ces modifications n'existe plus : les tables qui le lisent n'afficheront pas de données.",
        )),
        (false, true) => Some(l.t(
            "The cache file these edits read their data from is gone: the project's own data is shown instead.",
            "Le fichier de cache d'où ces modifications lisaient leurs données n'existe plus : les données du projet lui-même sont affichées.",
        )),
        (true, true) => Some(l.t(
            "The data folder and the cache file these edits read are gone: some tables will show no data.",
            "Le dossier de données et le fichier de cache que lisaient ces modifications n'existent plus : certaines tables n'afficheront pas de données.",
        )),
    }
}

/// Where a journal a running session holds is open: this window (another tab) or another
/// instance, named by its process id and start time.
fn held_text(l: Lang, h: &Value) -> String {
    if h.get("this_instance").and_then(Value::as_bool) == Some(true) {
        return l
            .t(
                "Open in another tab of this window: its edits are still being made there.",
                "Ouvert dans un autre onglet de cette fenêtre : ses modifications y sont encore en cours.",
            )
            .to_string();
    }
    let pid = h.get("pid").and_then(Value::as_u64).unwrap_or(0);
    let started = h.get("started_ms").and_then(Value::as_u64).unwrap_or(0) / 1000;
    crate::tr!(
        l,
        "Open in another running BIcraft (process {pid}, started {started}): save or close it there.",
        "Ouvert dans un autre BIcraft en cours d'exécution (processus {pid}, démarré le {started}) : enregistrez-le ou fermez-le là-bas.",
        pid,
        started = fmt_date(started)
    )
}

/// The recovery prompt: the open file has edits another session left unsaved.
pub fn prompt(app: &mut App, ctx: &egui::Context) {
    if app.confirm.is_some() || app.form.is_some() || app.palette.is_some() {
        return;
    }
    // (nothing is recovered over unsaved edits, but for what is left of these)
    let dirty = crate::registry::dirty(snap(app));
    let Some(offer) = offers(app)
        .into_iter()
        .filter(|o| !dirty || refused_edit(o).is_some())
        .find(|o| !app.recovery.seen.contains(&asked(o)))
    else {
        return;
    };
    let question = asked(&offer);
    let stopped = refused_edit(&offer);
    let id = offer.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let reader = app.access.as_deref() == Some("reader");
    let recoverable = offer.get("recoverable").and_then(Value::as_bool) == Some(true) && !reader;
    let label = offer
        .get("label")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("—")
        .to_string();
    let (mut recover, mut discard) = (false, false);
    let mut later = crate::keyboard::escape(ctx);
    egui::Window::new(l.t("Recover unsaved changes", "Récupérer les modifications non enregistrées"))
        .id(egui::Id::unique("bicraft-recovery-prompt"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, -40.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 440.0);
            widgets::dialog_body(ui, "bicraft-recovery-body", |ui| {
            if let Some((edit, why)) = &stopped {
                ui.label(crate::tr!(l, "An edit of “{label}” could not be made again ({edit}): {why}", "Une modification de “{label}” n'a pas pu être refaite ({edit}) : {why}", label = clip(&label, 80), edit = clip(edit, 80), why = clip(why, 400)));
                ui.add_space(4.0);
                ui.label(RichText::new(l.t("Leave it out to recover those after it.", "Laissez-la de côté pour récupérer les suivantes.")).color(t.text_dim));
            } else {
            ui.label(crate::tr!(l, "BIcraft kept edits to “{label}” that were not saved (the app or the tab closed before a save).", "BIcraft a gardé des modifications de “{label}” qui n'ont pas été enregistrées (l'application ou l'onglet s'est fermé avant un enregistrement).", label = clip(&label, 80)));
            }
            ui.add_space(4.0);
            ui.label(RichText::new(offer_detail(l, &offer)).color(t.text_dim));
            if let Some(note) = offer_note(l, &offer) {
                ui.add_space(6.0);
                let color = if recoverable { t.text_dim } else { t.err_text };
                ui.label(RichText::new(format!("⚠ {note}")).color(color));
            }
            if let Some(note) = data_note(l, &offer) {
                ui.add_space(6.0);
                ui.label(RichText::new(format!("⚠ {note}")).color(t.text_dim));
            }
            });
            let primary = widgets::Primary {
                label: match stopped {
                    Some(_) => l.t("Leave it out and go on", "La laisser et continuer"),
                    None => l.t("Recover", "Récupérer"),
                },
                enabled: recoverable,
                why: if reader {
                    l.t("read-only access", "accès en lecture seule")
                } else {
                    l.t("cannot be replayed", "ne peut pas être rejoué")
                },
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Later", "Plus tard"), |ui| {
                discard = ui
                    .add_enabled(!reader, egui::Button::new(l.t("Discard", "Abandonner")))
                    .why_disabled(l.t("read-only access", "accès en lecture seule"))
                    .clicked();
            });
            recover = footer.ok();
            later |= footer.cancel.clicked();
        });
    if recover {
        app.recovery.seen.insert(question);
        let params = match stopped {
            Some(_) => json!({"id": id, "skip": true}),
            None => json!({"id": id}),
        };
        app.run(call("recovery.apply", params), Then::Recovery("recovery.apply"));
    } else if discard {
        app.recovery.seen.insert(question);
        app.run(
            call("recovery.discard", json!({"id": id})),
            Then::Recovery("recovery.discard"),
        );
    } else if later {
        app.recovery.seen.insert(question);
    }
}

/// The answer of a recovery command or an automatic save.
pub fn answer(app: &mut App, what: &'static str, r: Result<Value, String>) {
    let l = app.lang;
    match (what, r) {
        ("recovery.list", Ok(v)) => {
            // the journals other running sessions hold come after, each naming its instance
            let rows = ["offers", "held"]
                .iter()
                .filter_map(|k| v.get(*k).and_then(Value::as_array))
                .flatten()
                .cloned()
                .collect();
            app.recovery.all = Some(rows);
        }
        ("recovery.list", Err(_)) => app.recovery.all = Some(Vec::new()),
        ("recovery.apply", Ok(v)) => {
            let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0);
            let data_errors: Vec<&str> = v
                .pointer("/data/errors")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|e| e.get("error").and_then(Value::as_str))
                        .collect()
                })
                .unwrap_or_default();
            if v.get("complete").and_then(Value::as_bool) == Some(true) && !data_errors.is_empty() {
                app.error = Some(crate::tr!(
                    l,
                    "⚠ Recovered {changes}; some tables will show no data: {data_errors}",
                    "⚠ Récupéré : {changes} ; certaines tables n'afficheront pas de données : {data_errors}",
                    changes = edits_text(l, n("applied")),
                    data_errors = clip(&data_errors.join("; "), 400)
                ));
            } else if v.get("complete").and_then(Value::as_bool) == Some(true) {
                app.status = crate::tr!(
                    l,
                    "Recovered {changes}",
                    "Récupéré : {changes}",
                    changes = edits_text(l, n("applied"))
                );
            } else {
                let why = v.pointer("/failed/error").and_then(Value::as_str).unwrap_or("");
                app.error = Some(crate::tr!(
                    l,
                    "✕ Recovery stopped after {applied} / {total}: {why}",
                    "✕ La récupération s'est arrêtée après {applied} / {total} : {why}",
                    applied = n("applied"),
                    total = n("total"),
                    why = clip(why, 400)
                ));
            }
            app.recovery.all = None;
        }
        ("recovery.discard", Ok(_)) => {
            app.status = l
                .t("Unsaved edits discarded", "Modifications abandonnées")
                .to_string();
            app.recovery.all = None;
        }
        ("autosave", r) => {
            app.autosave.pending = false;
            match r {
                Ok(_) => {
                    app.recovery.saves = app.recovery.saves.saturating_add(1);
                    app.status = l
                        .t("Saved automatically", "Enregistré automatiquement")
                        .to_string();
                }
                Err(e) => {
                    let text = crate::tr!(
                        l,
                        "✕ Automatic save: {error}",
                        "✕ Enregistrement automatique : {error}",
                        error = clip(&e, 500)
                    );
                    // it goes with the next save that succeeds, automatic or not
                    app.failed = Some((crate::actions::file_save().id, text.clone()));
                    app.error = Some(text);
                }
            }
        }
        (id, Err(e)) => app.error = Some(format!("✕ {id}: {}", clip(&e, 600))),
        _ => {}
    }
}

/// The File view's recoverable files: the shell's list (the desktop's recovery folder) without
/// an open document, else the active session's `recovery.list {all: true}` once per revision.
fn rows(app: &mut App, now: f64) -> Vec<Value> {
    if !app.has_doc() {
        if let Some(list) = &app.shell.recovery_list {
            let stale = app.recovery.read_at.is_none_or(|t| now - t >= LIST_EVERY_SECS);
            if stale || app.recovery.all.is_none() {
                app.recovery.all = Some(list());
                app.recovery.read_at = Some(now);
            }
        }
        return app.recovery.all.clone().unwrap_or_default();
    }
    let rev = snap(app).and_then(|s| s.get("revision")).and_then(Value::as_u64);
    let enabled = snap(app).is_some_and(|s| s.get("recovery").is_some_and(Value::is_object));
    if enabled && rev.is_some() && app.recovery.asked_rev != rev {
        app.recovery.asked_rev = rev;
        app.run(
            call("recovery.list", json!({"all": true})),
            Then::Recovery("recovery.list"),
        );
    }
    app.recovery.all.clone().unwrap_or_default()
}

/// The File view's Home section: files with unsaved edits left by earlier sessions (nothing
/// when there are none). Open opens the file; the prompt then offers to recover. A model never
/// saved has no file to open: on the desktop (its own recovery folder) its Recover opens it in
/// a new tab of its own ([`Origin::Recovered`]); elsewhere it replaces the open document's
/// content with it (as New model does), so it needs an open document without unsaved edits.
pub fn home_section(app: &mut App, ui: &mut Ui) {
    let now = ui.ctx().input(|i| i.time);
    let rows = rows(app, now);
    if rows.is_empty() {
        return;
    }
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.label(
        RichText::new(l.t(
            "Recover unsaved changes",
            "Récupérer les modifications non enregistrées",
        ))
        .font(theme::bold(16.0))
        .color(t.text),
    );
    ui.add_space(2.0);
    ui.label(
        RichText::new(l.t(
            "Edits a crash or a closed window left unsaved. Open the file to recover or discard them.",
            "Des modifications non enregistrées laissées par un arrêt ou une fenêtre fermée. Ouvrez le fichier pour les récupérer ou les abandonner.",
        ))
        .small()
        .color(t.text_dim),
    );
    ui.add_space(6.0);
    let mut open: Option<String> = None;
    let mut recover: Option<(String, String)> = None;
    let reader = app.access.as_deref() == Some("reader");
    // the desktop's own recovery folder: a never-saved model comes back in a new tab of its own;
    // elsewhere (a server's journals) it replaces the open tab's content
    let new_tab = app.shell.recovery_list.is_some();
    let can_recover_new = (new_tab || app.loaded.is_some()) && !reader;
    for (i, o) in rows.iter().take(MAX_ROWS).enumerate() {
        let untitled = o.get("base").and_then(Value::as_str) == Some("untitled");
        let path = if untitled {
            l.t("New model, never saved", "Nouveau modèle, jamais enregistré")
        } else {
            o.get("path").and_then(Value::as_str).unwrap_or("")
        };
        let label = o
            .get("label")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(path);
        let gone = o.get("base").and_then(Value::as_str) == Some("missing");
        // held by a running session: nothing to recover here, the row says where it is open
        let held = o.get("held").filter(|h| h.is_object());
        ui.push_id(("bicraft-recovery-row", i), |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 90.0);
                    ui.label(
                        RichText::new(clip(label, 80))
                            .font(theme::bold(13.0))
                            .color(t.text),
                    );
                    let detail = match held {
                        Some(h) => format!("{} · {}", clip(path, 120), held_text(l, h)),
                        None => format!("{} · {}", clip(path, 120), offer_detail(l, o)),
                    };
                    ui.label(RichText::new(detail).small().color(t.text_dim));
                });
                if held.is_some() {
                    return;
                }
                if untitled {
                    let ok = can_recover_new && o.get("recoverable").and_then(Value::as_bool) == Some(true);
                    let why = if reader {
                        l.t("Read-only access.", "Accès en lecture seule.")
                    } else {
                        l.t(
                            "Open a file first: the recovered model replaces it in its tab, as New model does.",
                            "Ouvrez d'abord un fichier : le modèle récupéré le remplace dans son onglet, comme Nouveau modèle.",
                        )
                    };
                    if ui
                        .add_enabled(ok, egui::Button::new(l.t("Recover", "Récupérer")))
                        .why_disabled(why)
                        .clicked()
                    {
                        recover = o
                            .get("id")
                            .and_then(Value::as_str)
                            .map(|id| (id.to_string(), label.to_string()));
                    }
                } else if ui
                    .add_enabled(
                        !gone && !path.is_empty(),
                        egui::Button::new(l.t("Open", "Ouvrir")),
                    )
                    .why(
                        !gone && !path.is_empty(),
                        l.t("The file is no longer there.", "Le fichier n'est plus là."),
                    )
                    .clicked()
                {
                    open = Some(path.to_string());
                }
            });
        });
        ui.add_space(4.0);
    }
    ui.add_space(14.0);
    if let Some((id, name)) = recover {
        app.recovery.seen.insert(id.clone());
        app.recovery.all = None;
        app.recovery.read_at = None;
        if new_tab {
            let lang = app.ui_tag.clone();
            app.open_origin(Origin::Recovered { id, name, lang });
        } else {
            app.run(
                call("recovery.apply", json!({"id": id})),
                Then::Recovery("recovery.apply"),
            );
        }
        app.close_backstage_now = true;
    }
    if let Some(p) = open {
        if app.shell.workspace.is_some() && !app.shell.caps.open_files {
            app.open_ws_file(&p);
        } else {
            app.open_path(Path::new(&p));
        }
        app.close_backstage_now = true;
    }
}

/// The status bar's hint: how many unsaved edits the journal keeps (or that it failed).
pub fn status_pill(app: &App) -> Option<(String, Color32, String)> {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let r = snap(app)?.get("recovery").filter(|r| r.is_object())?;
    if let Some(e) = r.get("error").and_then(Value::as_str) {
        return Some((
            l.t("Recovery journal: error", "Journal de récupération : erreur")
                .to_string(),
            t.warn,
            clip(e, 300),
        ));
    }
    let n = r.get("edits").and_then(Value::as_u64).unwrap_or(0);
    let copy = r.get("copy").and_then(Value::as_bool) == Some(true);
    if n == 0 && !copy {
        return None;
    }
    Some((
        crate::tr!(
            l,
            "Recovery: {changes}",
            "Récupération : {changes}",
            changes = edits_text(l, n.max(1))
        ),
        t.ok,
        l.t(
            "After a crash, opening the file offers the unsaved edits back.",
            "Après un arrêt brutal, rouvrir le fichier propose les modifications non enregistrées.",
        )
        .to_string(),
    ))
}

/// Why autosave does not apply to the active document (`None`: it does).
pub fn autosave_refusal(app: &App) -> Option<&'static str> {
    let l = app.lang;
    let s = snap(app)?;
    if s.pointer("/view/limits/autosave").and_then(Value::as_bool) == Some(false) {
        return Some(l.t(
            "This server does not allow automatic saves (bicraft-cli serve --allow-autosave).",
            "Ce serveur n'autorise pas l'enregistrement automatique (bicraft-cli serve --allow-autosave).",
        ));
    }
    if app.access.as_deref() == Some("reader") {
        return Some(l.t("Read-only access.", "Accès en lecture seule."));
    }
    match s.pointer("/source/kind").and_then(Value::as_str) {
        Some("project") => None,
        Some("package") => Some(l.t(
            "Not offered for PBIX and PBIT files: every save repacks the whole file, which takes seconds to minutes on large files. Unsaved edits are still kept for recovery.",
            "Pas proposé pour les fichiers PBIX et PBIT : chaque enregistrement réécrit tout le fichier, ce qui prend des secondes, voire des minutes, pour un gros fichier. Les modifications non enregistrées restent gardées pour la récupération.",
        )),
        _ => Some(l.t(
            "Offered for PBIP projects only.",
            "Proposé pour les projets PBIP seulement.",
        )),
    }
}

/// The words of "Save automatically", around its minutes and its seconds: each choice's name, then
/// the text after its number.
pub fn autosave_words(l: Lang) -> [(&'static str, &'static str); 2] {
    let ([every], min) = crate::i18n::around!(l, "Every {n} min", "Toutes les {n} min", n);
    let ([after], idle) = crate::i18n::around!(
        l,
        "After {n} s without an edit",
        "Après {n} s sans modification",
        n
    );
    [(every, min), (after, idle)]
}

/// The File view's Info section: "Save automatically" and the journal's state.
pub fn info_section(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.add_space(14.0);
    ui.label(
        RichText::new(l.t("Save automatically", "Enregistrer automatiquement"))
            .font(theme::bold(14.0))
            .color(t.text),
    );
    let mut mode = app.prefs.autosave;
    let (mut every, mut idle) = (AUTOSAVE_EVERY_SECS / 60, AUTOSAVE_IDLE_SECS);
    let [(every_word, min), (after_word, idle_words)] = autosave_words(l);
    match mode {
        Autosave::Every(s) => every = (s / 60).max(1),
        Autosave::Idle(s) => idle = s,
        Autosave::Off => {}
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .radio(matches!(mode, Autosave::Off), l.t("Off", "Non"))
            .clicked()
        {
            mode = Autosave::Off;
        }
        if ui.radio(matches!(mode, Autosave::Every(_)), every_word).clicked() {
            mode = Autosave::Every(every.saturating_mul(60));
        }
        let max_min = AUTOSAVE_MAX_SECS / 60;
        if ui
            .add(egui::DragValue::new(&mut every).range(1..=max_min).suffix(min))
            .changed()
            && matches!(mode, Autosave::Every(_))
        {
            mode = Autosave::Every(every.saturating_mul(60));
        }
        if ui.radio(matches!(mode, Autosave::Idle(_)), after_word).clicked() {
            mode = Autosave::Idle(idle);
        }
        if ui
            .add(
                egui::DragValue::new(&mut idle)
                    .range(AUTOSAVE_MIN_SECS..=AUTOSAVE_MAX_SECS)
                    .suffix(idle_words),
            )
            .changed()
            && matches!(mode, Autosave::Idle(_))
        {
            mode = Autosave::Idle(idle);
        }
    });
    if mode != app.prefs.autosave {
        app.prefs.autosave = mode;
        app.save_prefs();
    }
    if let Some(why) = autosave_refusal(app) {
        ui.label(RichText::new(why).small().color(t.text_dim));
    }
    ui.label(RichText::new(journal_text(app)).small().color(t.text_dim));
}

/// What the auto-recovery journal holds for the open file, in a sentence (File › Info, Options ›
/// Current file › Auto recovery).
pub fn journal_text(app: &App) -> String {
    let l = app.lang;
    let journal = snap(app)
        .and_then(|s| s.get("recovery"))
        .filter(|r| r.is_object());
    match journal {
        None => l
            .t(
                "Auto-recovery is off for this file: unsaved edits are lost if the app closes.",
                "La récupération automatique est désactivée pour ce fichier : les modifications non enregistrées sont perdues si l'application se ferme.",
            )
            .to_string(),
        Some(r) => {
            let n = r.get("edits").and_then(Value::as_u64).unwrap_or(0);
            crate::tr!(l, "Unsaved edits are kept ({changes})", "Les modifications non enregistrées sont gardées ({changes})", changes = edits_text(l, n))
        }
    }
}

/// Autosave: saves the active document's PBIP project when the preference's delay has passed,
/// through the ordinary `file.save` (with the server's conflict checks). Never two saves of one
/// document in flight. The window runs it for every open document in turn, each swapped in with
/// its own clock ([`App::logic`]).
pub fn tick(app: &mut App, ctx: &egui::Context) {
    let mode = app.prefs.autosave;
    if mode == Autosave::Off || app.autosave.pending || autosave_refusal(app).is_some() {
        return;
    }
    let Some(s) = snap(app) else { return };
    let now = ctx.input(|i| i.time);
    let rev = s.get("revision").and_then(Value::as_u64);
    let dirty = ["model", "report", "queries"]
        .iter()
        .any(|k| s.pointer(&format!("/dirty/{k}")).and_then(Value::as_bool) == Some(true));
    let r = &mut app.autosave;
    if r.rev != rev {
        r.rev = rev;
        r.changed_at = now;
    }
    if !dirty {
        r.dirty_since = None;
        return;
    }
    let since = *r.dirty_since.get_or_insert(now);
    let (due, wait) = match mode {
        Autosave::Every(secs) => {
            let from = since.max(r.saved_at);
            (now - from >= f64::from(secs), f64::from(secs) - (now - from))
        }
        Autosave::Idle(secs) => (
            now - r.changed_at >= f64::from(secs),
            f64::from(secs) - (now - r.changed_at),
        ),
        Autosave::Off => (false, 0.0),
    };
    if due && now - r.saved_at >= MIN_GAP_SECS {
        r.saved_at = now;
        r.pending = true;
        app.run(crate::actions::file_save(), Then::Recovery("autosave"));
    } else {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.clamp(0.2, 60.0)));
    }
}

/// The active document is closed without saving: its own journal goes (`recovery.discard
/// {current: true}`), when its session keeps one.
pub fn discard_current(app: &mut App) {
    let journaled = snap(app).is_some_and(|s| s.get("recovery").is_some_and(Value::is_object));
    if journaled && app.access.as_deref() != Some("reader") {
        app.run(call("recovery.discard", json!({"current": true})), Then::Nothing);
    }
}
