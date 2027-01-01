//! The heat grid in the window: its cell in the Visualizations pane's gallery and the visual menu's
//! Turn into a heat grid, both `visual.heat_grid`; and what the command changed in the model, said
//! in the status bar.
//!
//! Role: create visual (ui)

use serde_json::{Value, json};

use crate::App;
use crate::i18n::Lang;
use crate::ribbon::VisualSel;

pub const COMMAND: &str = "visual.heat_grid";
/// The picture of the gallery's cell ([`crate::icons::paint_visual_type`]).
pub const PICTURE: &str = "heatGrid";

pub fn name(l: Lang) -> &'static str {
    l.t("Heat grid", "Grille de chaleur")
}

/// Whether visual `v` of the snapshot has what a heat grid shows: two columns and one value.
pub fn fits(v: &Value) -> bool {
    let (mut columns, mut values) = (0, 0);
    for i in crate::panes::items_of(v) {
        match i.kind.as_str() {
            "column" => columns += 1,
            "measure" | "aggregation" => values += 1,
            _ => return false,
        }
    }
    (columns, values) == (2, 1)
}

/// Whether the selected visual can be turned into one.
pub fn selection_fits(app: &App) -> bool {
    app.cmd
        .visual
        .as_ref()
        .and_then(|s| crate::rich::snap_visual(app, &s.page, &s.visual))
        .is_some_and(fits)
}

/// The gallery's cell clicked: turns the selected visual when it fits, else asks for the fields.
pub fn pick(app: &mut App, sel: Option<&VisualSel>) {
    if let Some(sel) = sel
        && selection_fits(app)
    {
        crate::panes::exec(app, COMMAND, json!({"page": sel.page, "visual": sel.visual}));
        return;
    }
    let page = app.page_names().get(app.active_page()).map(|p| p.0.clone());
    crate::form::open(app, COMMAND, json!({ "page": page }));
}

/// Says in the status bar what `visual.heat_grid`'s answer `v` changed in the model, which no
/// picture of the page shows.
pub fn answered(app: &mut App, v: &Value) {
    let l = app.lang;
    let text = |c: &Value, k: &str| c.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let said: Vec<String> = crate::panes::arr(v.get("model_changes"))
        .iter()
        .map(|c| {
            let (column, by) = (text(c, "column"), text(c, "sort_by_column"));
            let added: Vec<&str> = crate::panes::arr(c.get("added"))
                .iter()
                .filter_map(Value::as_str)
                .collect();
            if added.is_empty() {
                crate::tr!(
                    l,
                    "Heat grid: {column} is now sorted in the model by {by}, in calendar order (Undo takes both back)",
                    "Grille de chaleur : {column} est maintenant triée dans le modèle par {by}, dans l'ordre du calendrier (Annuler défait les deux)",
                    column,
                    by
                )
            } else {
                crate::tr!(
                    l,
                    "Heat grid: {column} is shown in calendar order, through hidden columns added to the model: {added} (Undo takes them back)",
                    "Grille de chaleur : {column} suit l'ordre du calendrier, par des colonnes masquées ajoutées au modèle : {added} (Annuler les retire)",
                    column,
                    added = added.join(", ")
                )
            }
        })
        .collect();
    if !said.is_empty() {
        app.status = said.join(" · ");
    }
}
