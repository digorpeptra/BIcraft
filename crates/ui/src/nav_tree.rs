//! The Navigator's tree (G58): a hierarchical source's items (Impala, Spark's hierarchical view,
//! Snowflake, Databricks, BigQuery…, whose queries navigate by `{[Name=…]}` more than once) drawn
//! as Power BI Desktop draws them, a collapsible folder per database or catalog (and schema, for
//! three levels) holding its tables, instead of one flat `database.table` list. Folders start
//! collapsed and show how many of their tables are checked; the search box finds tables in every
//! folder and opens the folders that hold them (Desktop's searches the open folders only). Arrows
//! move between rows, Right/Left open and close a folder, Space checks a table, Enter previews it.
//! Pure view state: the items, their queries and the names Load gives them do not change.
//! Role: navigate table (ui)

use std::collections::{BTreeMap, BTreeSet};

use egui::{Align2, CornerRadius, Id, Key, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::app::clip;
use crate::get_data::{Item, Nav};
use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets;

/// A row's height.
const ROW_H: f32 = 22.0;
/// The indent of each level.
const INDENT: f32 = 16.0;
/// The side of a table's check box.
const BOX: f32 = 13.0;
/// Most levels a query's navigation may have to be drawn as a tree (deeper: a flat item).
const MAX_DEPTH: usize = 8;

/// A row of the tree.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    /// A database, catalog or schema: its path from the root, whether it is open, and how many
    /// of the tables under it are checked, of how many.
    Folder {
        path: Vec<String>,
        open: bool,
        checked: usize,
        total: usize,
    },
    /// Item `index` of the Navigator at `depth`, shown as `label`.
    Item {
        index: usize,
        depth: usize,
        label: String,
    },
}

impl Row {
    fn depth(&self) -> usize {
        match self {
            Row::Folder { path, .. } => path.len().saturating_sub(1),
            Row::Item { depth, .. } => *depth,
        }
    }

    fn id(&self) -> Id {
        match self {
            Row::Folder { path, .. } => Id::unique(("bicraft-get-data-folder", path)),
            Row::Item { index, .. } => Id::unique(("bicraft-get-data-row", *index)),
        }
    }
}

/// The names an item's query navigates to, in order: the text literals of its `{[Name=…]}`
/// steps (`Source{[Name="default",Kind="Schema"]}[Data]`, then
/// `default_Schema{[Name="sales",Kind="Table"]}[Data]` give `default`, `sales`); the folders
/// are all but the last. `None` for an item of a flat list (fewer than two such steps, a
/// literal that does not read, or a last step keyed otherwise: `Synapse.Contents()`'s
/// `{[Name=…]}` steps reach the database whose tables `{[Schema=…,Item=…]}` lists flat).
pub fn tree_path(it: &Item) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut last_by_name = false;
    for (at, _) in it.m.match_indices("{[") {
        let rest = it.m.get(at.checked_add(2)?..)?.trim_start();
        let Some(rest) = rest
            .strip_prefix("Name")
            .and_then(|r| r.trim_start().strip_prefix('='))
        else {
            last_by_name = false;
            continue;
        };
        last_by_name = true;
        out.push(m_literal(rest.trim_start())?);
        if out.len() > MAX_DEPTH {
            return None;
        }
    }
    (out.len() >= 2 && last_by_name).then_some(out)
}

/// The text of the M text literal `s` starts with (`""` a quote, `#(cr)`, `#(lf)`, `#(tab)`,
/// `#(#)` and `#(XXXX)` escapes); `None` when it does not start with one or is not closed.
fn m_literal(s: &str) -> Option<String> {
    let mut chars = s.strip_prefix('"')?.chars().peekable();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' if chars.peek() == Some(&'"') => {
                chars.next();
                out.push('"');
            }
            '"' => return Some(out),
            '#' if chars.peek() == Some(&'(') => {
                chars.next();
                let mut esc = String::new();
                for e in chars.by_ref() {
                    if e == ')' {
                        break;
                    }
                    esc.push(e);
                }
                for part in esc.split(',') {
                    match part {
                        "cr" => out.push('\r'),
                        "lf" => out.push('\n'),
                        "tab" => out.push('\t'),
                        "#" => out.push('#'),
                        hex => out.push(u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)?),
                    }
                }
            }
            c => out.push(c),
        }
    }
    None
}

/// Whether the Navigator draws a tree: one of its items is a hierarchical Navigator's.
pub fn is_tree(n: &Nav) -> bool {
    n.items.iter().any(|it| tree_path(it).is_some())
}

/// Each item's path: its folders and its shown name (an item of a flat list: its name alone).
fn paths(n: &Nav) -> Vec<Vec<String>> {
    n.items
        .iter()
        .map(|it| tree_path(it).unwrap_or_else(|| vec![it.name.clone()]))
        .collect()
}

/// Whether a table shown as `label` matches the search `needle` (lower case; empty: all).
fn hit(label: &str, needle: &str) -> bool {
    needle.is_empty() || bicraft_env::letters::searched(label).contains(needle)
}

/// Opens the folders holding a table the search matches (the search finds tables in closed
/// folders too).
pub fn open_matches(n: &mut Nav) {
    let needle = bicraft_env::letters::searched(n.search.trim());
    if needle.is_empty() {
        return;
    }
    for p in paths(n) {
        if let Some((leaf, folders)) = p.split_last()
            && hit(leaf, &needle)
        {
            for k in 1..=folders.len() {
                if let Some(f) = folders.get(..k) {
                    n.expanded.insert(f.to_vec());
                }
            }
        }
    }
}

/// The rows shown: the folders (open or closed) and the tables of the open ones, in the order
/// the source listed them; with a search, only the tables it matches and their folders.
pub fn rows(n: &Nav) -> Vec<Row> {
    let paths = paths(n);
    let mut counts: BTreeMap<&[String], (usize, usize)> = BTreeMap::new();
    for (i, p) in paths.iter().enumerate() {
        for k in 1..p.len() {
            if let Some(f) = p.get(..k) {
                let c = counts.entry(f).or_default();
                c.1 = c.1.saturating_add(1);
                if n.checked.contains(&i) {
                    c.0 = c.0.saturating_add(1);
                }
            }
        }
    }
    let needle = bicraft_env::letters::searched(n.search.trim());
    let shown: Vec<(usize, &[String])> = paths
        .iter()
        .enumerate()
        .filter(|(_, p)| p.last().is_some_and(|leaf| hit(leaf, &needle)))
        .map(|(i, p)| (i, p.as_slice()))
        .collect();
    let mut out = Vec::new();
    level(&shown, 0, &counts, &n.expanded, &mut out);
    out
}

/// The rows of `entries` (items sharing their first `depth` names) at `depth`.
fn level(
    entries: &[(usize, &[String])],
    depth: usize,
    counts: &BTreeMap<&[String], (usize, usize)>,
    expanded: &BTreeSet<Vec<String>>,
    out: &mut Vec<Row>,
) {
    let mut done: BTreeSet<&str> = BTreeSet::new();
    for (i, p) in entries {
        let rest = p.get(depth..).unwrap_or_default();
        let Some(first) = rest.first() else { continue };
        if rest.len() == 1 {
            out.push(Row::Item {
                index: *i,
                depth,
                label: first.clone(),
            });
            continue;
        }
        if !done.insert(first.as_str()) {
            continue;
        }
        let Some(path) = p.get(..=depth) else { continue };
        let (checked, total) = counts.get(path).copied().unwrap_or_default();
        let open = expanded.contains(path);
        out.push(Row::Folder {
            path: path.to_vec(),
            open,
            checked,
            total,
        });
        if open {
            let inner: Vec<(usize, &[String])> = entries
                .iter()
                .filter(|(_, q)| q.len() > depth.saturating_add(1) && q.get(depth) == Some(first))
                .copied()
                .collect();
            level(&inner, depth.saturating_add(1), counts, expanded, out);
        }
    }
}

/// Draws the tree; returns the item to preview (clicked, or Enter on its row).
pub fn show(ui: &mut Ui, n: &mut Nav, l: Lang, t: &Tokens) -> Option<usize> {
    let rows = rows(n);
    let ids: Vec<Id> = rows.iter().map(Row::id).collect();
    let mut select = None;
    let mut focus: Option<Id> = None;
    for (k, row) in rows.iter().enumerate() {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width().max(60.0), ROW_H), Sense::hover());
        let id = row.id();
        let resp = ui.interact(rect, id, Sense::click());
        let x = rect.min.x + row.depth() as f32 * INDENT;
        let p = ui.painter();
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
        match row {
            Row::Folder {
                path,
                open,
                checked,
                total,
            } => {
                if resp.hovered() {
                    p.rect_filled(rect, CornerRadius::same(4), t.hover);
                }
                let c = pos2(x + 7.0, rect.center().y);
                if *open {
                    widgets::chevron(p, c, 3.5, t.text);
                } else {
                    p.line_segment(
                        [pos2(c.x - 2.0, c.y - 4.0), pos2(c.x + 2.0, c.y)],
                        Stroke::new(1.2, t.text),
                    );
                    p.line_segment(
                        [pos2(c.x + 2.0, c.y), pos2(c.x - 2.0, c.y + 4.0)],
                        Stroke::new(1.2, t.text),
                    );
                }
                let name = path.last().map_or("", String::as_str);
                let label = crate::tr!(
                    l,
                    "{name}  ({checked} of {total} checked)",
                    "{name}  ({checked} sur {total} coché(s))",
                    name = clip(name, 60),
                    checked,
                    total
                );
                p.text(
                    pos2(x + 16.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    &label,
                    egui::TextStyle::Body.resolve(ui.style()),
                    t.text,
                );
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TreeItem, true, &label));
                let open = *open;
                crate::widgets::unrolled(ui.ctx(), id, open);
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
                    _ => resp.clicked(),
                };
                if toggle && !n.expanded.remove(path) {
                    n.expanded.insert(path.clone());
                }
            }
            Row::Item { index, label, .. } => {
                let Some(it) = n.items.get(*index) else { continue };
                let ok = it.error.is_none();
                let mut on = n.checked.contains(index);
                if n.selected == Some(*index) {
                    p.rect_filled(rect, CornerRadius::same(4), t.selected);
                } else if resp.hovered() {
                    p.rect_filled(rect, CornerRadius::same(4), t.hover);
                }
                // the check box: a part of the row (one stop for Tab), clicked on its own
                let b = Rect::from_center_size(pos2(x + 16.0 + BOX / 2.0, rect.center().y), vec2(BOX, BOX));
                let check = ui.interact(b, id.with("check"), Sense::CLICK);
                let name = crate::tr!(l, "Load {name}", "Charger {name}", name = it.name);
                check.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ok, on, &name));
                let kind = crate::get_data::kind_text(&it.kind, l);
                let text = format!("{}  ({kind})", clip(label, 60));
                let ink = if it.hidden || !ok { t.text_dim } else { t.text };
                let p = ui.painter();
                p.rect(
                    b,
                    CornerRadius::same(2),
                    if on && ok { t.accent } else { t.field_bg },
                    Stroke::new(1.0, if ok { t.border } else { t.disabled }),
                    StrokeKind::Inside,
                );
                if on {
                    let s = BOX / 2.0;
                    let c = b.center();
                    p.line(
                        vec![
                            pos2(c.x - s * 0.55, c.y),
                            pos2(c.x - s * 0.15, c.y + s * 0.45),
                            pos2(c.x + s * 0.6, c.y - s * 0.45),
                        ],
                        Stroke::new(1.6, if ok { t.accent_text } else { t.disabled }),
                    );
                }
                p.text(
                    pos2(b.max.x + 6.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    &text,
                    egui::TextStyle::Body.resolve(ui.style()),
                    ink,
                );
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::TreeItem, true, on, &text));
                let resp = match &it.error {
                    Some(e) => resp.on_hover_text(format!("⚠ {}", clip(e, 300))),
                    None => resp,
                };
                if ok && (check.clicked() || keys == Some(Key::Space)) {
                    on = !on;
                    if on {
                        n.checked.insert(*index);
                    } else {
                        n.checked.remove(index);
                    }
                } else if resp.clicked() && keys != Some(Key::Space) {
                    select = Some(*index);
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
    select
}
