//! The values of the visual the keyboard is on, as a table in the accessibility tree: what a
//! chart draws, read cell by cell (docs/dev/desktop.md "Keyboard navigation and screen readers").
//! Under the node of the focused visual (`crate::visual_focus`), and under the page's in focus
//! mode (`crate::focus`; Show as a table draws them, `crate::focus_table`), a table named after the visual holds a row of
//! column headers, the first [`MAX_ROWS`] rows and the totals drawn, each cell as the visual writes it
//! (`bicraft_render::words`, as the browser's report in words, `crate::outline`). Made when a
//! screen reader is listening, and again only when the snapshot or the page changes. It takes
//! neither the pointer nor the focus, and draws nothing.
//! Role: describe visual accessibility

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_render::FontBook;
use bicraft_render::words::{TextTable, text_tables};
use egui::accesskit::Role;
use egui::{Id, Rect, Sense, Ui, UiBuilder, WidgetInfo};
use serde_json::Value;

use crate::App;

/// Most rows and columns of a visual's values.
const MAX_ROWS: usize = 50;
const MAX_COLUMNS: usize = 30;

/// The values of the page's visuals, kept from one frame to the next.
#[derive(Default)]
pub struct Values {
    fonts: Option<FontBook>,
    of: Option<(Arc<Value>, usize)>,
    tables: HashMap<String, Arc<TextTable>>,
}

impl Values {
    /// Lets go of the snapshot they were read from; the fonts stay.
    pub(crate) fn forget(&mut self) {
        self.of = None;
        self.tables.clear();
    }
}

/// The values of visual `name` of the page shown.
fn values(app: &mut App, name: &str) -> Option<Arc<TextTable>> {
    let snap = Arc::clone(&app.loaded.as_ref()?.snap);
    let page = app.active_page();
    let known = app
        .visual_values
        .of
        .as_ref()
        .is_some_and(|(s, p)| Arc::ptr_eq(s, &snap) && *p == page);
    if !known {
        let faces = app.faces.shared();
        let v = &mut app.visual_values;
        let fonts = v.fonts.get_or_insert_with(|| crate::pages::font_book_with(faces));
        v.tables = text_tables(&snap, page, fonts, None, MAX_ROWS, &HashMap::new())
            .into_iter()
            .map(|(name, t)| (name, Arc::new(t)))
            .collect();
        v.of = Some((snap, page));
    }
    app.visual_values.tables.get(name).cloned()
}

/// Lays the values of the visual the keyboard is on over it (the page is `page` on screen, at
/// `zoom`; `owner` is the page's widget).
pub fn show(app: &mut App, ui: &Ui, owner: Id, page: Rect, zoom: f32) {
    let ctx = ui.ctx().clone();
    // nobody listens: egui builds no accessibility tree
    if ctx.accesskit_node_builder(owner, |_| ()).is_none() {
        return;
    }
    let (name, parent) = match crate::focus::current(app) {
        // the table drawn beside the visual holds them (crate::focus_table)
        Some(f) if f.table => return,
        Some(f) => (f.visual, owner),
        None => {
            let Some(v) = crate::visual_focus::focused(app, &ctx) else {
                return;
            };
            let id = crate::visual_focus::id(&v);
            (v, id)
        }
    };
    let Some(stop) =
        crate::visual_focus::order(app).and_then(|(_, stops)| stops.into_iter().find(|s| s.name == name))
    else {
        return;
    };
    let Some(t) = values(app, &name) else { return };
    // a slicer's items are check boxes already (crate::slicer_items)
    if t.choices.is_some() || t.columns.is_empty() {
        return;
    }
    let l = app.lang;
    let label = if t.total > t.rows.len() {
        crate::tr!(
            l,
            "Values of {name}, the first {n} rows",
            "Valeurs de {name}, les {n} premières lignes",
            name = stop.label,
            n = t.rows.len()
        )
    } else {
        crate::tr!(l, "Values of {name}", "Valeurs de {name}", name = stop.label)
    };
    let columns = t.columns.len().min(MAX_COLUMNS);
    let label = if t.columns.len() > columns {
        crate::tr!(
            l,
            "{label}, the first {n} of {total} columns",
            "{label}, les {n} premières colonnes sur {total}",
            label,
            n = columns,
            total = t.columns.len()
        )
    } else {
        label
    };
    let rect = crate::canvas::to_screen(page, zoom, stop.rect);
    let base = Id::unique("bicraft-visual-values").with(&name);
    let part = |id: Id, parent: Id, role: Role| {
        Ui::new(
            ctx.clone(),
            id,
            UiBuilder::new()
                .layer_id(ui.layer_id())
                .max_rect(rect)
                .accessibility_parent(parent)
                .accessibility_role(role),
        )
    };
    let table = part(base, parent, Role::Table);
    ctx.accesskit_node_builder(table.unique_id(), |n| {
        n.set_label(label);
        n.set_read_only();
        n.set_row_count(t.total.saturating_add(t.totals.len()).saturating_add(1));
        n.set_column_count(t.columns.len());
    });
    // the totals after the last row of the result, read or not
    let after = t.total.max(t.rows.len()).saturating_add(1);
    let rows = std::iter::once(&t.columns).chain(&t.rows).enumerate();
    for (i, cells) in rows.chain(
        t.totals
            .iter()
            .enumerate()
            .map(|(i, r)| (after.saturating_add(i), r)),
    ) {
        let role = if i == 0 { Role::ColumnHeader } else { Role::Cell };
        let row = part(base.with(i), table.unique_id(), Role::Row);
        ctx.accesskit_node_builder(row.unique_id(), |n| n.set_row_index(i));
        for (c, text) in cells.iter().take(columns).enumerate() {
            let id = base.with((i, c));
            let cell = row.interact(rect, id, Sense::hover());
            cell.widget_info(|| WidgetInfo::labeled(role, true, text));
            ctx.accesskit_node_builder(id, |n| {
                n.set_row_index(i);
                n.set_column_index(c);
            });
        }
    }
}
