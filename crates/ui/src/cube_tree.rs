//! The Navigator's cube fields (G21, G58): under a cube or a perspective of an Analysis Services
//! or AtScale Navigator, its dimensions, their hierarchies and levels, and its measures by display
//! folder, as `source.navigate {view}` lists them, drawn as a tree with a check box per level and
//! measure. Checking a field asks the engine again (`source.navigate {view, fields}`), whose answer
//! gives the item its query (`Cube.Transform`) and makes it loadable; the UI writes no M. Folders
//! start closed; arrows move between rows, Right/Left open and close a folder or go to its parent,
//! Space checks a field. BIcraft's own layout (docs/formats/xmla.md, *Navigator*).
//! Role: navigate column measure (ui)

use std::collections::BTreeSet;

use egui::{Align2, CornerRadius, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::Value;

use crate::app::clip;
use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets;

/// A row's height.
const ROW_H: f32 = 22.0;
/// The indent of each level.
const INDENT: f32 = 16.0;
/// The side of a field's check box.
const BOX: f32 = 13.0;
/// Most dimensions, levels or measures read from an answer.
const MAX_FIELDS: usize = 10_000;

/// A hierarchy of a dimension: its unique name, caption and levels (unique name, caption).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hierarchy {
    pub name: String,
    pub caption: String,
    pub levels: Vec<(String, String)>,
}

/// A dimension: its unique name, caption and hierarchies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dimension {
    pub name: String,
    pub caption: String,
    pub hierarchies: Vec<Hierarchy>,
}

/// A measure: its unique name, caption and display folder (empty: none).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measure {
    pub name: String,
    pub caption: String,
    pub folder: String,
}

/// What a cube holds, as `source.navigate {view}` answers it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fields {
    pub dimensions: Vec<Dimension>,
    pub measures: Vec<Measure>,
}

impl Fields {
    /// The fields of an answer (missing parts read as empty, at most [`MAX_FIELDS`] of each).
    pub fn of(v: &Value) -> Self {
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let list = |v: &Value, k: &str| -> Vec<Value> {
            v.get(k)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(MAX_FIELDS)
                .cloned()
                .collect()
        };
        Fields {
            dimensions: list(v, "dimensions")
                .iter()
                .map(|d| Dimension {
                    name: s(d, "name"),
                    caption: s(d, "caption"),
                    hierarchies: list(d, "hierarchies")
                        .iter()
                        .map(|h| Hierarchy {
                            name: s(h, "name"),
                            caption: s(h, "caption"),
                            levels: list(h, "levels")
                                .iter()
                                .map(|l| (s(l, "name"), s(l, "caption")))
                                .collect(),
                        })
                        .collect(),
                })
                .collect(),
            measures: list(v, "measures")
                .iter()
                .map(|m| Measure {
                    name: s(m, "name"),
                    caption: s(m, "caption"),
                    folder: s(m, "folder"),
                })
                .collect(),
        }
    }
}

/// The fields of one cube item and what is chosen (pure view state but the answer read).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cube {
    /// `None` while the engine reads them; an error says why they could not be read.
    pub fields: Option<Result<Fields, String>>,
    /// The unique names of the levels and measures checked, in the order they were checked.
    pub chosen: Vec<String>,
    /// The open folders, by key ([`Row::Folder`]).
    pub expanded: BTreeSet<String>,
    /// Bumped by every request: an older answer is dropped.
    pub seq: u64,
}

/// A row of the tree.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// A dimension (`d:` and its unique name), a hierarchy (`h:`), the measures (`m`) or a
    /// display folder (`f:` and its path): its key, depth, text and whether it is open.
    Folder {
        key: String,
        depth: usize,
        text: String,
        open: bool,
    },
    /// A level or a measure: its unique name, depth and text.
    Field {
        name: String,
        depth: usize,
        text: String,
    },
}

impl Row {
    fn depth(&self) -> usize {
        match self {
            Row::Folder { depth, .. } | Row::Field { depth, .. } => *depth,
        }
    }

    fn id(&self, item: usize) -> Id {
        match self {
            Row::Folder { key, .. } => Id::unique(("bicraft-cube-folder", item, key)),
            Row::Field { name, .. } => Id::unique(("bicraft-cube-field", item, name)),
        }
    }
}

/// The rows shown: each dimension, inside it its hierarchies, inside them their levels; then the
/// measures, those of a display folder inside it; a closed folder's rows left out.
pub fn rows(c: &Cube, f: &Fields, l: Lang) -> Vec<Row> {
    let mut out = Vec::new();
    let folder = |key: String, depth: usize, caption: &str, kind: &str| Row::Folder {
        open: c.expanded.contains(&key),
        text: format!("{}  ({kind})", clip(caption, 60)),
        key,
        depth,
    };
    let field = |name: &str, depth: usize, caption: &str, kind: &str| Row::Field {
        name: name.to_string(),
        depth,
        text: format!("{}  ({kind})", clip(caption, 60)),
    };
    for d in &f.dimensions {
        let key = format!("d:{}", d.name);
        let open = c.expanded.contains(&key);
        out.push(folder(key, 0, &d.caption, l.t("dimension", "dimension")));
        if !open {
            continue;
        }
        for h in &d.hierarchies {
            let key = format!("h:{}", h.name);
            let open = c.expanded.contains(&key);
            out.push(folder(key, 1, &h.caption, l.t("hierarchy", "hiérarchie")));
            if open {
                for (name, caption) in &h.levels {
                    out.push(field(name, 2, caption, l.t("level", "niveau")));
                }
            }
        }
    }
    if f.measures.is_empty() {
        return out;
    }
    let open = c.expanded.contains("m");
    out.push(folder(
        "m".into(),
        0,
        l.t("Measures", "Mesures"),
        l.t("measures", "mesures"),
    ));
    if !open {
        return out;
    }
    let measure = l.t("measure", "mesure");
    for m in f.measures.iter().filter(|m| m.folder.is_empty()) {
        out.push(field(&m.name, 1, &m.caption, measure));
    }
    let mut folders: Vec<&str> = Vec::new();
    for m in &f.measures {
        if !m.folder.is_empty() && !folders.contains(&m.folder.as_str()) {
            folders.push(&m.folder);
        }
    }
    for name in folders {
        let key = format!("f:{name}");
        let open = c.expanded.contains(&key);
        out.push(folder(
            key,
            1,
            &name.replace('\\', " › "),
            l.t("folder", "dossier"),
        ));
        if open {
            for m in f.measures.iter().filter(|m| m.folder == name) {
                out.push(field(&m.name, 2, &m.caption, measure));
            }
        }
    }
    out
}

/// Draws the fields of the cube item `item`; returns whether a field was checked or unchecked
/// (`c.chosen` changed).
pub fn show(ui: &mut Ui, item: usize, c: &mut Cube, l: Lang, t: &Tokens) -> bool {
    let f = match &c.fields {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(
                    egui::RichText::new(l.t("Reading the cube's fields…", "Lecture des champs du cube…"))
                        .color(t.text_dim),
                );
            });
            return false;
        }
        Some(Err(e)) => {
            ui.label(egui::RichText::new(format!("⚠ {}", clip(e, 300))).color(t.warn));
            return false;
        }
        Some(Ok(f)) => f.clone(),
    };
    let rows = rows(c, &f, l);
    let ids: Vec<Id> = rows.iter().map(|r| r.id(item)).collect();
    let mut changed = false;
    let mut focus: Option<Id> = None;
    for (k, row) in rows.iter().enumerate() {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().max(60.0), ROW_H), Sense::hover());
        let id = row.id(item);
        let resp = ui.interact(rect, id, Sense::click());
        // one level deeper than the item it belongs to
        let x = rect.min.x + (row.depth() + 1) as f32 * INDENT;
        // the arrows move between the rows, not egui's own way
        let keys = if resp.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        vertical_arrows: true,
                        ..Default::default()
                    },
                )
            });
            ui.input(|i| {
                [
                    Key::ArrowUp,
                    Key::ArrowDown,
                    Key::ArrowLeft,
                    Key::ArrowRight,
                    Key::Space,
                ]
                .into_iter()
                .find(|key| i.modifiers.is_none() && i.key_pressed(*key))
            })
        } else {
            None
        };
        if resp.gained_focus() {
            resp.scroll_to_me(None);
        }
        let parent = || {
            rows.get(..k)?
                .iter()
                .rposition(|r| {
                    matches!(r, Row::Folder { .. }) && r.depth().checked_add(1) == Some(row.depth())
                })
                .and_then(|j| ids.get(j).copied())
        };
        match keys {
            Some(Key::ArrowUp) => focus = k.checked_sub(1).and_then(|j| ids.get(j).copied()),
            Some(Key::ArrowDown) => focus = k.checked_add(1).and_then(|j| ids.get(j).copied()),
            _ => {}
        }
        if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
        }
        match row {
            Row::Folder { key, text, open, .. } => {
                let p = ui.painter();
                let center = pos2(x + 7.0, rect.center().y);
                if *open {
                    widgets::chevron(p, center, 3.5, t.text);
                } else {
                    p.line_segment(
                        [
                            pos2(center.x - 2.0, center.y - 4.0),
                            pos2(center.x + 2.0, center.y),
                        ],
                        Stroke::new(1.2, t.text),
                    );
                    p.line_segment(
                        [
                            pos2(center.x + 2.0, center.y),
                            pos2(center.x - 2.0, center.y + 4.0),
                        ],
                        Stroke::new(1.2, t.text),
                    );
                }
                p.text(
                    pos2(x + 16.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    text,
                    egui::TextStyle::Body.resolve(ui.style()),
                    t.text,
                );
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TreeItem, true, text));
                let open = *open;
                ui.ctx()
                    .accesskit_node_builder(id, |node| node.set_expanded(open));
                let toggle = match keys {
                    Some(Key::ArrowRight) if !open => true,
                    Some(Key::ArrowRight) => {
                        focus = ids.get(k.saturating_add(1)).copied().filter(|_| {
                            rows.get(k.saturating_add(1))
                                .is_some_and(|r| r.depth() > row.depth())
                        });
                        false
                    }
                    Some(Key::ArrowLeft) if open => true,
                    Some(Key::ArrowLeft) => {
                        focus = parent();
                        false
                    }
                    Some(Key::Space) => true,
                    _ => resp.clicked(),
                };
                if toggle && !c.expanded.remove(key) {
                    c.expanded.insert(key.clone());
                }
            }
            Row::Field { name, text, .. } => {
                let on = c.chosen.contains(name);
                let b = Rect::from_center_size(pos2(x + BOX / 2.0, rect.center().y), vec2(BOX, BOX));
                let p = ui.painter();
                p.rect(
                    b,
                    CornerRadius::same(2),
                    if on { t.accent } else { t.field_bg },
                    Stroke::new(1.0, t.border),
                    StrokeKind::Inside,
                );
                if on {
                    let s = BOX / 2.0;
                    let ctr = b.center();
                    p.line(
                        vec![
                            pos2(ctr.x - s * 0.55, ctr.y),
                            pos2(ctr.x - s * 0.15, ctr.y + s * 0.45),
                            pos2(ctr.x + s * 0.6, ctr.y - s * 0.45),
                        ],
                        Stroke::new(1.6, t.accent_text),
                    );
                }
                p.text(
                    pos2(b.max.x + 6.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    text,
                    egui::TextStyle::Body.resolve(ui.style()),
                    t.text,
                );
                // the whole row is the check box: one stop for Tab, Space or a click checks it
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, on, text));
                if resp.clicked() || keys == Some(Key::Space) {
                    if on {
                        c.chosen.retain(|n| n != name);
                    } else {
                        c.chosen.push(name.clone());
                    }
                    changed = true;
                }
                if keys == Some(Key::ArrowLeft) {
                    focus = parent();
                }
            }
        }
    }
    if let Some(id) = focus {
        ui.memory_mut(|m| m.request_focus(id));
    }
    changed
}
