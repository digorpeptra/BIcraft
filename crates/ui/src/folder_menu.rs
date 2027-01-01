//! A display folder's right-click menu, the same in the Data panes of the Report view, the Data
//! view and the Model view (G166, G190; docs/dev/interface.md "Right-click menus"): New measure (the
//! formula bar, the measure added in the folder), New folder, Rename, Delete folder (its objects
//! and subfolders move up to where it was) and Unhide all; and the dialog of New folder, and of
//! Rename in the Data and Model views (the Report view renames in its tree). A display folder
//! exists only through the objects in it, so New folder asks for a name and for the columns,
//! measures and hierarchies of the table to put in it (those selected in the pane ticked), and
//! moves them into `<folder>\<name>` with one `model.set_properties` (one undo step); with no
//! object ticked, Create is greyed and says why, so an empty folder is never written.
//! Role: edit column measure (ui)

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::App;
use crate::i18n::Lang;
use crate::model_view::{Item, Sel};
use crate::widgets;

/// Most objects the New folder dialog lists.
const MAX_LISTED: usize = 2_000;

/// What a folder's menu item asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum FolderAct {
    /// Commands sent as they are (Delete folder, Unhide all).
    Calls(Vec<(&'static str, Value)>),
    /// New measure: `measure.add`'s params (the formula bar opens on it).
    NewMeasure(Value),
    /// Rename the folder (table, path).
    Rename(String, String),
    /// A new folder inside the folder (table, path).
    NewFolder(String, String),
}

/// An object of a table that a display folder holds: its kind as `model.set_properties` names
/// it (`column`, `measure`, `hierarchy`) and its name.
pub type Object = (&'static str, String);

/// The open dialog: New folder inside `path` (`rename` false) or Rename of `path`.
#[derive(Debug, Clone, PartialEq)]
pub struct Dialog {
    pub table: String,
    pub path: String,
    pub rename: bool,
    pub name: String,
    /// The objects ticked (New folder).
    pub picked: BTreeSet<Object>,
    /// The name field takes the focus (once, when the dialog opens).
    focus: bool,
}

/// The display folder of `o` (`\`-separated levels), empty at the table's root.
fn folder_of(o: &Value) -> String {
    crate::panes::folder_parts(o.get("display_folder").and_then(Value::as_str)).join("\\")
}

/// Every display folder of snapshot table `tv` (its columns', measures' and hierarchies'
/// folders and the folders above them), in tree order: (path, depth from 0).
pub fn folders(tv: &Value, columns_only: bool) -> Vec<(String, usize)> {
    let keys: &[&str] = if columns_only {
        &["columns"]
    } else {
        &["columns", "measures", "hierarchy_levels"]
    };
    let mut all: BTreeSet<Vec<String>> = BTreeSet::new();
    for k in keys {
        for o in tv
            .get(*k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_LISTED)
        {
            let parts: Vec<String> =
                crate::panes::folder_parts(o.get("display_folder").and_then(Value::as_str))
                    .into_iter()
                    .map(str::to_string)
                    .collect();
            for n in 1..=parts.len() {
                if let Some(p) = parts.get(..n) {
                    all.insert(p.to_vec());
                }
            }
        }
    }
    all.into_iter()
        .map(|p| (p.join("\\"), p.len().saturating_sub(1)))
        .collect()
}

/// Whether `o` lies directly in folder `path` (empty: the table's root).
pub fn in_folder(o: &Value, path: &str) -> bool {
    folder_of(o) == path
}

/// The folder's menu items; returns the one clicked (the menu closes). `state` gives a
/// command's state (greyed with its reason when refused).
pub fn items(
    ui: &mut egui::Ui,
    tv: &Value,
    path: &str,
    state: impl Fn(&str) -> Result<(), String>,
    l: Lang,
) -> Option<FolderAct> {
    let table = tv
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut out = None;
    ui.set_min_width(170.0);
    let new_measure = crate::registry::find("measure.add").map_or("New measure", |c| c.text(l));
    if crate::menus::item(ui, new_measure, &state("measure.add"), l) {
        out = Some(FolderAct::NewMeasure(
            json!({"table": table, "display_folder": path}),
        ));
    }
    if crate::menus::item(
        ui,
        l.t("New folder", "Nouveau dossier"),
        &state(crate::panes::UNHIDE),
        l,
    ) {
        out = Some(FolderAct::NewFolder(table.clone(), path.to_string()));
    }
    ui.separator();
    let parent: Vec<&str> = crate::panes::folder_parts(Some(path))
        .split_last()
        .map(|(_, p)| p.to_vec())
        .unwrap_or_default();
    let moved = crate::panes::refolder(tv, path, |rest| {
        parent.iter().chain(rest).copied().collect::<Vec<_>>().join("\\")
    });
    let st = calls_state(&moved, &state);
    if crate::menus::item(ui, l.t("Rename", "Renommer"), &st, l) {
        out = Some(FolderAct::Rename(table.clone(), path.to_string()));
    }
    if crate::menus::item(ui, l.t("Delete folder", "Supprimer le dossier"), &st, l) {
        out = Some(FolderAct::Calls(moved));
    }
    let unhide = crate::panes::unhide_call(tv, Some(path));
    let st = match &unhide {
        None => Err(l
            .t("nothing in it is hidden.", "rien n'y est masqué.")
            .to_string()),
        Some(_) => state(crate::panes::UNHIDE),
    };
    if crate::menus::item(ui, l.t("Unhide all", "Tout afficher"), &st, l)
        && let Some(p) = unhide
    {
        out = Some(FolderAct::Calls(vec![(crate::panes::UNHIDE, p)]));
    }
    if out.is_some() {
        ui.close();
    }
    out
}

/// The state of an item that sends `calls` (the first refused command's reason).
fn calls_state(
    calls: &[(&'static str, Value)],
    state: &impl Fn(&str) -> Result<(), String>,
) -> Result<(), String> {
    calls
        .iter()
        .map(|(id, _)| state(id))
        .find(Result::is_err)
        .unwrap_or(Ok(()))
}

/// Runs a folder's item from the Data view's or the Model view's pane: commands at once, New
/// measure in the formula bar, New folder and Rename in their dialog.
pub fn run(app: &mut App, act: FolderAct) {
    match act {
        FolderAct::Calls(calls) => {
            for (id, p) in calls {
                crate::panes::exec(app, id, p);
            }
        }
        FolderAct::NewMeasure(p) => crate::ribbon::invoke(app, "measure.add", p),
        FolderAct::Rename(table, path) => {
            let name = path.rsplit('\\').next().unwrap_or_default().to_string();
            app.panes.folder_dialog = Some(Dialog {
                table,
                path,
                rename: true,
                name,
                picked: BTreeSet::new(),
                focus: true,
            });
        }
        FolderAct::NewFolder(table, path) => {
            let picked = selected(app, &table);
            app.panes.folder_dialog = Some(Dialog {
                table,
                path,
                rename: false,
                name: String::new(),
                picked,
                focus: true,
            });
        }
    }
}

/// The objects of `table` selected in the pane shown: the Model view's selection, the Data
/// view's column.
fn selected(app: &App, table: &str) -> BTreeSet<Object> {
    let mut out = BTreeSet::new();
    match app.tab {
        crate::app::Tab::Model => {
            for s in app.model_view.selection() {
                let o = match s {
                    Sel::Column { table: t, name } if t == table => ("column", name),
                    Sel::Measure { table: t, name } if t == table => ("measure", name),
                    Sel::Item(Item::Hierarchy { table: t, name }) if t == table => ("hierarchy", name),
                    _ => continue,
                };
                out.insert(o);
            }
        }
        crate::app::Tab::Data => {
            if app.cmd.data.table.as_deref() == Some(table)
                && let Some(c) = app.cmd.data.column.clone()
            {
                out.insert(("column", c));
            }
        }
        _ => {}
    }
    out
}

/// The snapshot table `table`.
fn table_value(app: &App, table: &str) -> Option<Value> {
    app.loaded
        .as_ref()?
        .snap
        .pointer("/model/tables")?
        .as_array()?
        .iter()
        .find(|t| t.get("name").and_then(Value::as_str) == Some(table))
        .cloned()
}

/// The objects of snapshot table `tv` the dialog lists: (kind, name, its folder).
fn objects(tv: &Value) -> Vec<(Object, String)> {
    let mut out = Vec::new();
    for (k, kind) in [
        ("columns", "column"),
        ("measures", "measure"),
        ("hierarchy_levels", "hierarchy"),
    ] {
        for o in tv
            .get(k)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_LISTED)
        {
            if let Some(n) = o.get("name").and_then(Value::as_str) {
                out.push(((kind, n.to_string()), folder_of(o)));
            }
        }
    }
    out
}

/// `model.set_properties`'s params that move `picked` of `table` into folder `folder`.
pub fn move_call(table: &str, picked: &BTreeSet<Object>, folder: &str) -> Value {
    let objects: Vec<Value> = picked
        .iter()
        .map(|(kind, name)| json!({"table": table, *kind: name}))
        .collect();
    json!({"objects": objects, "props": {"display_folder": folder}})
}

/// The folder's name typed, without the level separators; why it cannot be used.
fn clean_name(name: &str, l: Lang) -> Result<String, String> {
    let n = name.trim().replace(['\\', '/'], " ");
    if n.is_empty() {
        return Err(l
            .t("Type the folder's name.", "Saisissez le nom du dossier.")
            .to_string());
    }
    Ok(n)
}

/// The New folder or Rename dialog, when open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.panes.folder_dialog.take() else {
        return;
    };
    let Some(tv) = table_value(app, &d.table) else {
        app.panes.folder_dialog = None;
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    let mut send: Option<Vec<(&'static str, Value)>> = None;
    let title = if d.rename {
        l.t("Rename folder", "Renommer le dossier")
    } else {
        l.t("New folder", "Nouveau dossier")
    };
    let state = crate::ribbon::state(app, crate::panes::UNHIDE);
    egui::Window::new(title)
        .id(egui::Id::unique("bicraft-folder-dialog"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 360.0);
            let (problem, r) = widgets::dialog_body(ui, "bicraft-folder-body", |ui| {
                let label = l.t("Folder name", "Nom du dossier");
                let lr = ui.label(label);
                let r = ui
                    .add(
                        crate::text_box::TextEdit::singleline(&mut d.name)
                            .char_limit(256)
                            .desired_width(340.0),
                    )
                    .labelled_by(lr.id);
                if std::mem::take(&mut d.focus) {
                    r.request_focus();
                }
                let problem = match clean_name(&d.name, l) {
                    Err(why) => Some(why),
                    Ok(_) if !d.rename && d.picked.is_empty() => Some(
                        l.t(
                            "Tick at least one field: a display folder exists only through the fields in it.",
                            "Cochez au moins un champ : un dossier d'affichage n'existe que par ses champs.",
                        )
                        .to_string(),
                    ),
                    Ok(_) => state.clone().err(),
                };
                if !d.rename {
                    ui.add_space(6.0);
                    ui.label(l.t("Fields to put in it", "Champs à y placer"));
                    egui::ScrollArea::vertical()
                        .id_salt("bicraft-folder-fields")
                        .max_height(260.0)
                        .show(ui, |ui| {
                            for ((kind, name), folder) in objects(&tv) {
                                let mut on = d.picked.contains(&(kind, name.clone()));
                                let text = if folder.is_empty() {
                                    name.clone()
                                } else {
                                    format!("{name} ({folder})")
                                };
                                if ui.checkbox(&mut on, text).changed() {
                                    if on {
                                        d.picked.insert((kind, name));
                                    } else {
                                        d.picked.remove(&(kind, name));
                                    }
                                }
                            }
                        });
                }
                if let Some(why) = &problem {
                    ui.label(egui::RichText::new(why).color(crate::theme::Tokens::get(ui.ctx()).text_dim));
                }
                (problem, r)
            });
            let ok = widgets::Primary {
                label: if d.rename {
                    l.t("Rename", "Renommer")
                } else {
                    l.t("Create", "Créer")
                },
                enabled: problem.is_none(),
                why: problem.as_deref().unwrap_or_default(),
            };
            let footer = widgets::dialog_footer(ui, Some(ok), l.t("Cancel", "Annuler"), |_| {});
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (footer.ok() || enter)
                && problem.is_none()
                && let Ok(name) = clean_name(&d.name, l)
            {
                let parent: Vec<&str> = crate::panes::folder_parts(Some(&d.path))
                    .split_last()
                    .map(|(_, p)| p.to_vec())
                    .unwrap_or_default();
                send = Some(if d.rename {
                    crate::panes::refolder(&tv, &d.path, |rest| {
                        parent
                            .iter()
                            .copied()
                            .chain(std::iter::once(name.as_str()))
                            .chain(rest.iter().copied())
                            .collect::<Vec<_>>()
                            .join("\\")
                    })
                } else {
                    let folder = crate::panes::folder_parts(Some(&d.path))
                        .into_iter()
                        .chain(std::iter::once(name.as_str()))
                        .collect::<Vec<_>>()
                        .join("\\");
                    vec![(crate::panes::UNHIDE, move_call(&d.table, &d.picked, &folder))]
                });
            }
            close |= footer.cancel.clicked();
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    if let Some(calls) = send {
        for (id, p) in calls {
            crate::panes::exec(app, id, p);
        }
        close = true;
    }
    app.panes.folder_dialog = (open && !close).then_some(d);
}
