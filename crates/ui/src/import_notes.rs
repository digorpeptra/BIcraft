//! Import notes: what the reader of a file another tool wrote (`.vpax`, `.pbids`, M text, `.pqt`,
//! a Dataflow, a CDM `model.json`) remarked and left out of the model, from the snapshot's `import`
//! and from the `source_read` of `objects.import`; and what was done, on opening a project, about a
//! save that had been interrupted.
//!
//! The dialog opens by itself once such a file is read (after Get data, which a `.pbids` opens
//! first), the status bar's live region says how many notes there are, and the dialog comes back
//! from the status bar's button and from File › Info as long as the document is open.
//! Role: describe error (ui)

use egui::{Key, RichText, Ui};
use serde_json::Value;

use crate::App;
use crate::app::clip;
use crate::i18n::Lang;
use crate::theme::{self, Tokens};
use crate::widgets;

/// Most sources of `objects.import` remembered.
const MAX_IMPORTED: usize = 8;
/// Longest text of one line.
const MAX_LINE: usize = 600;

/// The dialog's state, per document.
#[derive(Debug, Default)]
pub struct ImportNotes {
    /// The dialog is open.
    pub open: bool,
    /// It opens once no other dialog is.
    waiting: bool,
    /// What the status bar says once the source has cleared its own message: a source does so
    /// right after the snapshot that brings the notes.
    say: Option<String>,
    /// The snapshot's `import` last seen.
    seen: Value,
    /// The `source_read` of the objects imported since, the last one last.
    imported: Vec<Value>,
}

/// What is said of one file.
#[derive(Debug, Default, PartialEq)]
struct Read {
    file: String,
    notes: Vec<String>,
    /// The places left out, each with how many times it was met.
    unread: Vec<(String, u64)>,
    /// Notes and places past those the engine lists.
    more: u64,
}

impl Read {
    fn count(&self) -> u64 {
        let listed = self.notes.len().saturating_add(self.unread.len());
        u64::try_from(listed)
            .unwrap_or(u64::MAX)
            .saturating_add(self.more)
    }
}

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

/// A note in the window's language; `None` for one the app answers itself: the Navigator, which
/// opening a `.pbids` shows.
fn words(n: &Value, l: Lang) -> Option<String> {
    let s = |k: &str| n.get(k).and_then(Value::as_str).unwrap_or_default();
    let kind = s("kind");
    Some(match kind {
        "navigator" => return None,
        "connections" => crate::tr!(
            l,
            "Its connections ({kinds}) are not imported: sign in to the sources again.",
            "Ses connexions ({kinds}) ne sont pas importées : reconnectez-vous aux sources.",
            kinds = s("connections")
        ),
        "no_query" => l
            .t("The file has no query.", "Le fichier ne contient aucune requête.")
            .to_string(),
        "outside_transform" => crate::tr!(
            l,
            "Query “{query}” stands for a mapping data flow kept outside the file: it does not run.",
            "La requête “{query}” représente un flux de données de mappage conservé hors du fichier : elle ne s'exécute pas.",
            query = s("query")
        ),
        "version" => crate::tr!(
            l,
            "The file says version {version}: it is read as version 0.1.",
            "Le fichier indique la version {version} : il est lu comme la version 0.1.",
            version = s("version")
        ),
        "many_connections" => crate::tr!(
            l,
            "The file holds {count} connections, one table for each. Power BI Desktop opens only files with one.",
            "Le fichier contient {count} connexions, une table pour chacune. Power BI Desktop n'ouvre que les fichiers qui en ont une.",
            count = s("count")
        ),
        "no_mode" => l
            .t(
                "The connection names no storage mode: Import is used.",
                "La connexion n'indique aucun mode de stockage : Import est utilisé.",
            )
            .to_string(),
        "hidden_folder" => l
            .t(
                "The folder is marked as hidden: it is not meant for other applications.",
                "Le dossier est marqué comme masqué : il n'est pas destiné à d'autres applications.",
            )
            .to_string(),
        "no_schema" => crate::tr!(
            l,
            "Entity “{entity}”: its schema document {document} could not be read, so its table has no columns.",
            "Entité “{entity}” : son document de schéma {document} n'a pas pu être lu, sa table n'a donc pas de colonnes.",
            entity = s("entity"),
            document = s("document")
        ),
        "no_manifest" => crate::tr!(
            l,
            "The manifest “{manifest}” ({document}) could not be read: its entities are left out.",
            "Le manifeste “{manifest}” ({document}) n'a pas pu être lu : ses entités sont omises.",
            manifest = s("manifest"),
            document = s("document")
        ),
        "changes_not_applied" => crate::tr!(
            l,
            "Entity “{entity}”: {count} files of changed or deleted rows are not applied. Its table has the rows as they were before.",
            "Entité “{entity}” : {count} fichiers de lignes modifiées ou supprimées ne sont pas appliqués. Sa table a les lignes d'avant.",
            entity = s("entity"),
            count = s("count")
        ),
        "pattern_files" => crate::tr!(
            l,
            "Entity “{entity}”: the pattern “{pattern}” stands for the {count} files there now. Open the manifest again when there are others.",
            "Entité “{entity}” : le modèle “{pattern}” désigne les {count} fichiers présents. Rouvrez le manifeste quand il y en a d'autres.",
            entity = s("entity"),
            pattern = s("pattern"),
            count = s("count")
        ),
        "pattern_empty" => crate::tr!(
            l,
            "Entity “{entity}”: the pattern “{pattern}” gives no file.",
            "Entité “{entity}” : le modèle “{pattern}” ne donne aucun fichier.",
            entity = s("entity"),
            pattern = s("pattern")
        ),
        "relationship_unknown" => l
            .t(
                "A relationship is left out: its columns are not in the file.",
                "Une relation est omise : ses colonnes ne sont pas dans le fichier.",
            )
            .to_string(),
        "no_queries" => l
            .t(
                "The file does not hold the queries: the tables have no source.",
                "Le fichier ne contient pas les requêtes : les tables n'ont pas de source.",
            )
            .to_string(),
        "no_rows" => l
            .t(
                "The file holds no data: the tables are empty.",
                "Le fichier ne contient pas de données : les tables sont vides.",
            )
            .to_string(),
        "hierarchy" => crate::tr!(
            l,
            "Hierarchy “{name}” is left out: its levels are not in the file.",
            "La hiérarchie “{name}” est omise : ses niveaux ne sont pas dans le fichier.",
            name = s("hierarchy")
        ),
        "reference_entity" => crate::tr!(
            l,
            "Entity “{entity}” is left out: it is entity “{source}” of another model.json.",
            "L'entité “{entity}” est omise : c'est l'entité “{source}” d'un autre model.json.",
            entity = s("entity"),
            source = s("source")
        ),
        "file_format" => crate::tr!(
            l,
            "The files of entity “{entity}” ({format}) are read as CSV.",
            "Les fichiers de l'entité “{entity}” ({format}) sont lus comme du CSV.",
            entity = s("entity"),
            format = s("format")
        ),
        "no_data" => crate::tr!(
            l,
            "Entity “{entity}” has no query and no data file: its table is empty.",
            "L'entité “{entity}” n'a ni requête ni fichier de données : sa table est vide.",
            entity = s("entity")
        ),
        "relationship" => crate::tr!(
            l,
            "Relationship {from} → {to} is left out: a column is missing.",
            "La relation {from} → {to} est omise : une colonne manque.",
            from = s("from"),
            to = s("to")
        ),
        "save_finished" => l
            .t(
                "The last save of this project was interrupted. It is finished now: all of it is in the project.",
                "Le dernier enregistrement de ce projet a été interrompu. Il est maintenant terminé : tout est dans le projet.",
            )
            .to_string(),
        "save_undone" | "save_dropped" => l
            .t(
                "The last save of this project did not complete. The project is as it was before that save.",
                "Le dernier enregistrement de ce projet n'a pas abouti. Le projet est tel qu'il était avant.",
            )
            .to_string(),
        "save_kept" => crate::tr!(
            l,
            "The last save of this project was interrupted, and its files changed since. They were left as they are; what was being saved is in the folder {folder}.",
            "Le dernier enregistrement de ce projet a été interrompu et ses fichiers ont changé depuis. Ils sont laissés tels quels ; ce qui était en cours d'enregistrement est dans le dossier {folder}.",
            folder = s("folder")
        ),
        "conflict_copies" => crate::tr!(
            l,
            "A synchronised folder kept copies of files changed on two machines, and somebody's work may be in them: {files}. Compare each with the file beside it, then remove it.",
            "Un dossier synchronisé a gardé des copies de fichiers modifiés sur deux machines, et le travail de quelqu'un peut s'y trouver : {files}. Comparez chacune au fichier voisin, puis supprimez-la.",
            files = s("files")
        ),
        "shifted_groups" => crate::tr!(
            l,
            "BIcraft 0.9.0 and before saved these groups wrongly, and their visuals are drawn outside them: {groups}. Analyze > Repair report puts them back.",
            "BIcraft 0.9.0 et les versions d'avant ont mal enregistré ces groupes, et leurs visuels sont dessinés en dehors : {groups}. Analyser > Réparer le rapport les remet en place.",
            groups = s("groups")
        ),
        // a kind this window does not know: the engine's own words
        _ => s("text").to_string(),
    })
}

/// Whether the model shown has table `name` without a column (its query has not run).
fn waits_for_columns(snap: &Value, name: &str) -> bool {
    let tables = snap.pointer("/model/tables").and_then(Value::as_array);
    tables
        .into_iter()
        .flatten()
        .find(|t| t.get("name").and_then(Value::as_str) == Some(name))
        .is_some_and(|t| list(t, "columns").is_empty())
}

/// What `v` (the engine's `import`) says of its file, for the model of `snap`; `None`: nothing.
fn read(v: &Value, snap: &Value, l: Lang) -> Option<Read> {
    let mut out = Read {
        file: v
            .get("file")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        ..Read::default()
    };
    let mut waiting: Vec<&str> = Vec::new();
    for n in list(v, "notes") {
        if n.get("kind").and_then(Value::as_str) == Some("no_columns") {
            let table = n.get("table").and_then(Value::as_str).unwrap_or_default();
            if waits_for_columns(snap, table) {
                waiting.push(table);
            }
        } else if let Some(w) = words(n, l) {
            out.notes.push(w);
        }
    }
    if !waiting.is_empty() {
        out.notes.push(crate::trn!(
            l,
            waiting.len(),
            [
                "{n} table has no columns until its query runs: {tables}",
                "{n} tables have no columns until their queries run: {tables}"
            ],
            [
                "{n} table n'a pas de colonnes tant que sa requête n'a pas été exécutée : {tables}",
                "{n} tables n'ont pas de colonnes tant que leurs requêtes n'ont pas été exécutées : {tables}"
            ],
            tables = waiting.join(", ")
        ));
    }
    let count = |x: &Value, k: &str| x.get(k).and_then(Value::as_u64).unwrap_or(0);
    out.unread = list(v, "unread")
        .iter()
        .filter_map(|u| Some((u.get("place")?.as_str()?.to_string(), count(u, "count"))))
        .collect();
    out.more = count(v, "more_notes").saturating_add(count(v, "more_unread"));
    (out.count() > 0).then_some(out)
}

/// What is said of the files the active document was read from.
fn reads(app: &App) -> Vec<Read> {
    let n = &app.cmd.import_notes;
    // (every frame: a document that no reader made costs nothing)
    if n.seen.is_null() && n.imported.is_empty() {
        return Vec::new();
    }
    let Some(snap) = app.loaded.as_ref().map(|x| &x.snap) else {
        return Vec::new();
    };
    std::iter::once(&n.seen)
        .chain(&n.imported)
        .filter_map(|v| read(v, snap, app.lang))
        .collect()
}

/// How many notes the active document has.
pub fn count(app: &App) -> u64 {
    reads(app).iter().map(Read::count).fold(0, u64::saturating_add)
}

/// The words of the button that opens the dialog.
pub fn label(n: u64, l: Lang) -> String {
    crate::tr!(l, "Import notes ({n})", "Notes d'import ({n})", n)
}

/// Has the status bar say the notes of `v` and the dialog open, each when it can.
fn announce(app: &mut App, v: &Value) {
    let Some(r) = app.loaded.as_ref().and_then(|x| read(v, &x.snap, app.lang)) else {
        return;
    };
    let said = crate::trn!(
        app.lang,
        r.count(),
        ["{n} note on reading {file}", "{n} notes on reading {file}"],
        [
            "{n} note sur la lecture de {file}",
            "{n} notes sur la lecture de {file}"
        ],
        file = clip(&r.file, 80)
    );
    app.cmd.import_notes.say = Some(said);
    app.cmd.import_notes.waiting = true;
}

/// A snapshot arrived: a file newly read by one of these readers has its notes said.
pub fn arrived(app: &mut App) {
    let Some(l) = &app.loaded else { return };
    let now = l.snap.get("import").unwrap_or(&Value::Null);
    if *now == app.cmd.import_notes.seen {
        return;
    }
    let now = now.clone();
    // another file: what was imported into the one before it goes with it
    app.cmd.import_notes = ImportNotes {
        seen: now.clone(),
        ..ImportNotes::default()
    };
    if !app.chrome.reading() {
        announce(app, &now);
    }
}

/// `objects.import` answered `v`: what the reader of its source left out.
pub fn imported(app: &mut App, v: &Value) {
    let Some(read) = v.get("source_read").filter(|r| r.is_object()) else {
        return;
    };
    if v.get("dry_run").and_then(Value::as_bool) == Some(true) {
        return;
    }
    let kept = &mut app.cmd.import_notes.imported;
    // the same file again: its notes once
    kept.retain(|x| x != read);
    if kept.len() >= MAX_IMPORTED {
        kept.remove(0);
    }
    kept.push(read.clone());
    announce(app, read);
    // (a command's answer: no source clears the status after it)
    if let Some(said) = app.cmd.import_notes.say.take() {
        app.status = said;
    }
}

/// The status bar's button, while the document has notes.
pub fn button(app: &mut App, ui: &mut Ui) {
    let n = count(app);
    if n == 0 {
        return;
    }
    let l = app.lang;
    let on = app.cmd.import_notes.open;
    let r = ui
        .add(egui::Button::selectable(on, label(n, l)))
        .on_hover_text(l.t(
            "What was left out or changed when the file was read",
            "Ce qui a été omis ou modifié à la lecture du fichier",
        ));
    if r.clicked() {
        app.cmd.import_notes.open = !on;
    }
}

/// How far the arrows pressed scroll the list, in points: it has no control to focus.
fn scrolled(ui: &Ui) -> f32 {
    ui.input(|i| {
        let n = |k: Key| i.num_presses(k) as f32;
        let lines = n(Key::ArrowUp) - n(Key::ArrowDown);
        lines * 24.0
    })
}

/// Draws the dialog when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.status.is_empty()
        && let Some(said) = app.cmd.import_notes.say.take()
    {
        app.status = said;
        ctx.request_repaint();
    }
    let n = &app.cmd.import_notes;
    if n.waiting && !app.keyboard.in_dialog() && app.cmd.get_data.is_none() && app.form.is_none() {
        app.cmd.import_notes.waiting = false;
        app.cmd.import_notes.open = true;
    }
    if !app.cmd.import_notes.open {
        return;
    }
    let reads = reads(app);
    let l = app.lang;
    let mut open = !reads.is_empty();
    let mut close = false;
    if open {
        egui::Window::new(l.t("Import notes", "Notes d'import"))
            .id(egui::Id::unique("bicraft-import-notes"))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                widgets::dialog_width(ui, 520.0);
                widgets::dialog_body(ui, "bicraft-import-notes-body", |ui| {
                    let by = scrolled(ui);
                    if by != 0.0 {
                        ui.scroll_with_delta(egui::vec2(0.0, by));
                    }
                    for r in &reads {
                        body(ui, r, l);
                    }
                });
                let footer = widgets::dialog_footer(ui, None, l.t("Close", "Fermer"), |_| {});
                close = footer.cancel.clicked();
            });
    }
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    app.cmd.import_notes.open = open && !close;
}

fn body(ui: &mut Ui, r: &Read, l: Lang) {
    let t = Tokens::get(ui.ctx());
    ui.label(
        RichText::new(clip(&r.file, 120))
            .font(theme::bold(15.0))
            .color(t.text),
    );
    for n in &r.notes {
        ui.label(RichText::new(format!("• {}", clip(n, MAX_LINE))).color(t.text));
    }
    if !r.unread.is_empty() {
        ui.add_space(6.0);
        ui.label(
            RichText::new(l.t(
                "In the file, but not in the model",
                "Dans le fichier, mais pas dans le modèle",
            ))
            .font(theme::bold(13.0))
            .color(t.text),
        );
        for (place, n) in &r.unread {
            let times = if *n > 1 { format!(" ×{n}") } else { String::new() };
            ui.label(RichText::new(format!("• {}{times}", clip(place, 300))).color(t.text));
        }
    }
    if r.more > 0 {
        ui.label(
            RichText::new(crate::trn!(
                l,
                r.more,
                ["{n} more not listed", "{n} more not listed"],
                ["{n} autre non listé", "{n} autres non listés"]
            ))
            .color(t.text_dim),
        );
    }
    ui.add_space(8.0);
}
