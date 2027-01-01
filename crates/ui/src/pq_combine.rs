//! The Power Query editor's Combine files window: the example file, what is read in it, its first
//! rows, and the queries `query.combine_files` writes, taken into the window's drafts on OK
//! (Microsoft Learn, "Combine files overview").
//!
//! Role: render query form

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::actions::Call;
use crate::app::{App, Then, clip};
use crate::get_data::{Preview, preview_of};
use crate::i18n::Lang;
use crate::pq_editor::{Editor, Form, Step, cell};
use crate::theme::{self, Tokens};

pub const COMBINE: &str = "query.combine_files";

/// Rows of the example shown.
const ROWS: usize = 6;
/// Most columns of the example shown.
const COLUMNS: usize = 12;

/// The window, open on a column of files.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Combine {
    pub column: String,
    /// The example file and the item read in it, as picked (none: the first).
    pub file: Option<String>,
    pub item: Option<String>,
    pub skip_errors: bool,
    /// The columns only other files have are kept too.
    pub all_columns: bool,
    pub reading: bool,
    /// The files there are to pick the example among, kept while another one is read.
    pub files: Vec<String>,
    pub answer: Option<Result<Value, String>>,
}

/// The column of files to combine: the one picked, else the only one, where the rows shown hold
/// files (`[Binary]`).
pub fn column(e: &Editor) -> Option<String> {
    let Some(Ok(p)) = &e.preview else { return None };
    let row = p.rows.first()?;
    let mut files = p
        .columns
        .iter()
        .zip(row)
        .filter(|(_, v)| v.as_str() == Some("[Binary]"))
        .map(|((n, _), _)| n);
    match e.columns.as_slice() {
        [] => files.next().filter(|_| files.next().is_none()).cloned(),
        [one] => files.find(|n| *n == one).cloned(),
        _ => None,
    }
}

/// Why there is nothing to combine.
pub fn why(l: Lang) -> &'static str {
    l.t(
        "Works on a column of files: the Content column of a folder's list.",
        "Agit sur une colonne de fichiers : la colonne Content de la liste d'un dossier.",
    )
}

/// The form for the files of `column`.
pub fn form(column: String) -> Form {
    Form::Combine(Combine {
        column,
        ..Combine::default()
    })
}

/// Reads the example with what is picked; another read asked for meanwhile is what is shown.
pub fn read(app: &mut App) {
    let french = app.lang == Lang::Fr;
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(qi) = e.selected else { return };
    let Some(q) = e.queries.get(qi) else { return };
    let Some(Form::Combine(f)) = &e.form else { return };
    let mut p = json!({"expression": q.draft, "of": q.name, "after": e.step, "column": f.column,
        "skip_errors": f.skip_errors, "all_columns": f.all_columns, "names": e.queries.iter().map(|q| &q.name).collect::<Vec<_>>()});
    if let Some(file) = &f.file {
        p["file"] = json!(file);
    }
    if let Some(item) = &f.item {
        p["item"] = json!(item);
    }
    if french {
        p["ui_language"] = json!("fr");
    }
    let p = crate::pq_editor::evaluated(e, qi, p);
    e.generation = e.generation.wrapping_add(1);
    let g = e.generation;
    if let Some(Form::Combine(f)) = e.form.as_mut() {
        f.reading = true;
    }
    app.run(
        Call {
            id: COMBINE,
            params: p,
        },
        Then::Pq(Step::Combined(g, qi)),
    );
}

impl Combine {
    pub fn answer(&mut self, r: Result<Value, String>) {
        self.reading = false;
        self.answer = Some(r.map_err(|e| clip(&e, 600)));
        if let Some(Ok(v)) = &self.answer {
            let text = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
            self.file = text("file");
            self.item = text("item");
            self.files = names(v, "files");
        }
    }

    /// What OK takes: the answer for what is picked.
    pub fn ready(&self) -> Option<&Value> {
        match &self.answer {
            Some(Ok(v)) if !self.reading => Some(v),
            _ => None,
        }
    }
}

fn names(v: &Value, key: &str) -> Vec<String> {
    let all = v.get(key).and_then(Value::as_array).into_iter().flatten();
    all.filter_map(|x| x.as_str().map(str::to_string)).collect()
}

/// The files' paths from the folder that holds them all.
fn within(files: &[String]) -> Vec<String> {
    let folder = |f: &str| f.rfind(['/', '\\']).map_or(0, |i| i.saturating_add(1));
    let mut common = files
        .first()
        .map_or("", |f| f.get(..folder(f)).unwrap_or_default());
    while !files.iter().all(|f| f.starts_with(common)) {
        let up = common.trim_end_matches(['/', '\\']);
        common = up.get(..folder(up)).unwrap_or_default();
    }
    let rest = |f: &String| f.strip_prefix(common).unwrap_or(f).to_string();
    files.iter().map(rest).collect()
}

/// The window's controls; true when the example must be read again.
pub fn show(ui: &mut Ui, f: &mut Combine, l: Lang, t: &Tokens) -> bool {
    let was = (f.file.clone(), f.item.clone(), f.skip_errors, f.all_columns);
    ui.label(RichText::new(l.t("Combine files", "Combiner les fichiers")).font(theme::bold(13.0)));
    if !f.files.is_empty() {
        let shown = within(&f.files);
        let at = f.files.iter().position(|x| Some(x) == f.file.as_ref());
        let mut name = at.and_then(|i| shown.get(i)).cloned().unwrap_or_default();
        crate::pq_editor::names_combo(
            ui,
            "pq-combine-file",
            l.t("Example file", "Fichier d'exemple"),
            &shown,
            &mut name,
        );
        let picked = shown.iter().position(|x| *x == name).and_then(|i| f.files.get(i));
        if let Some(file) = picked.cloned().filter(|x| Some(x) != f.file.as_ref()) {
            // what is read in it is found again: the other file may not have it
            f.item = None;
            f.file = Some(file);
        }
    }
    if let Some(Ok(v)) = &f.answer {
        let items = v.get("items").and_then(Value::as_array).into_iter().flatten();
        let items: Vec<String> = items
            .filter(|i| i.get("error").is_none_or(Value::is_null))
            .filter_map(|i| i.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        if items.len() > 1 {
            let mut item = f.item.clone().unwrap_or_default();
            crate::pq_editor::names_combo(
                ui,
                "pq-combine-item",
                l.t("Read in each file", "À lire dans chaque fichier"),
                &items,
                &mut item,
            );
            if Some(&item) != f.item.as_ref() && !item.is_empty() {
                f.item = Some(item);
            }
        }
    }
    ui.checkbox(
        &mut f.skip_errors,
        l.t("Skip files with errors", "Ignorer les fichiers avec des erreurs"),
    );
    ui.end_row();
    if f.ready().is_some_and(|v| !names(v, "other_columns").is_empty()) || f.all_columns {
        ui.checkbox(
            &mut f.all_columns,
            l.t(
                "Keep the columns only other files have",
                "Garder les colonnes que seuls d'autres fichiers ont",
            ),
        );
        ui.end_row();
    }
    if f.reading {
        ui.spinner();
        ui.label(l.t("Reading the example file…", "Lecture du fichier d'exemple…"));
    }
    match &f.answer {
        Some(Ok(v)) => {
            example(ui, v, l, t);
            ui.end_row();
            ui.label(
                RichText::new(l.t(
                    "Every file is read as this one. The query Transform Sample File holds the steps to change.",
                    "Chaque fichier est lu comme celui-ci. La requête Transform Sample File contient les étapes à modifier.",
                ))
                .color(t.text_dim),
            );
            let said = v.get("warnings").and_then(Value::as_array).into_iter().flatten();
            for w in said.filter_map(|w| w.get("message").and_then(Value::as_str)) {
                ui.end_row();
                let text = format!("⚠ {}", clip(&crate::engine_words::said(l, w), 400));
                let r = ui.label(RichText::new(&text).color(t.warn));
                crate::keyboard::live_region(ui.ctx(), r.id, &text);
            }
        }
        Some(Err(e)) => {
            let text = format!("⚠ {e}");
            let r = ui.label(RichText::new(&text).color(t.warn));
            crate::keyboard::live_region(ui.ctx(), r.id, &text);
        }
        None => {}
    }
    ui.end_row();
    was != (f.file.clone(), f.item.clone(), f.skip_errors, f.all_columns)
}

/// The first rows of the example.
fn example(ui: &mut Ui, v: &Value, l: Lang, t: &Tokens) {
    let Some(v) = v.get("example") else { return };
    let p: Preview = preview_of(v, ROWS);
    egui::ScrollArea::horizontal()
        .id_salt("bicraft-pq-combine")
        .show(ui, |ui| {
            egui::Grid::new("bicraft-pq-combine-rows")
                .spacing(egui::vec2(12.0, 2.0))
                .show(ui, |ui| {
                    for (n, _) in p.columns.iter().take(COLUMNS) {
                        ui.label(RichText::new(clip(n, 40)).font(theme::bold(12.0)));
                    }
                    ui.end_row();
                    for row in &p.rows {
                        for v in row.iter().take(COLUMNS) {
                            let color = if v.is_null() { t.text_faint } else { t.text };
                            ui.label(
                                RichText::new(clip(&cell(v, l), 40))
                                    .font(theme::font(12.0))
                                    .color(color),
                            );
                        }
                        ui.end_row();
                    }
                });
        });
}
