//! The axis of a chart that shows a date with its time: a point a minute, which nobody reads. The Build pane says
//! how many moments there are and offers to show them by day or month; the field's menu has the year and the hour too
//! (`visual.group_dates`, which takes the place of the field in one step).
//! Role: draw field (ui)

use std::collections::HashMap;

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::panes::Item;
use crate::ribbon::VisualSel;
use crate::theme::{self, Tokens};

pub const COMMAND: &str = "visual.group_dates";

/// More different moments than this on an axis, and the day or the month is offered.
pub const MANY: u64 = 300;

/// The different moments of the columns looked at, by table and column: `None` while the answer is awaited, 0 where
/// there is nothing to offer. Of the file `of`.
#[derive(Debug, Clone, Default)]
pub struct Moments {
    of: String,
    counts: HashMap<(String, String), Option<u64>>,
}

/// The units offered: the engine's word, its name in English and in French.
const UNITS: &[(&str, &str, &str)] = &[
    ("year", "Year", "Année"),
    ("month", "Month", "Mois"),
    ("day", "Day", "Jour"),
    ("hour", "Hour", "Heure"),
];

/// The name of the column that shows `column` by `unit`.
fn named(unit: &str, column: &str, l: Lang) -> String {
    match unit {
        "year" => crate::tr!(l, "{column} (year)", "{column} (année)", column),
        "month" => crate::tr!(l, "{column} (month)", "{column} (mois)", column),
        "hour" => crate::tr!(l, "{column} (hour)", "{column} (heure)", column),
        _ => crate::tr!(l, "{column} (day)", "{column} (jour)", column),
    }
}

/// The table and the column of `it` when it is a column of dates shown as it is.
fn date_column<'a>(model: Option<&'a Value>, it: &'a Item) -> Option<(&'a str, &'a str, &'a Value)> {
    let (table, column) = (it.table.as_deref()?, it.name.as_deref()?);
    if it.kind != "column" {
        return None;
    }
    let named = |v: &Value, n: &str| {
        v.get("name")
            .and_then(Value::as_str)
            .is_some_and(|x| x.eq_ignore_ascii_case(n))
    };
    let list = |v: &'a Value, k: &str| v.get(k).and_then(Value::as_array);
    let t = list(model?.get("model")?, "tables")?
        .iter()
        .find(|t| named(t, table))?;
    let c = list(t, "columns")?.iter().find(|c| named(c, column))?;
    (c.get("data_type").and_then(Value::as_str) == Some("dateTime")).then_some((table, column, t))
}

/// Whether the field's menu has *Show dates by*.
pub fn offered(model: Option<&Value>, it: &Item) -> bool {
    date_column(model, it).is_some()
}

fn params(sel: &VisualSel, it: &Item, index: usize, unit: usize, l: Lang) -> Option<Value> {
    let (unit, _, _) = UNITS.get(unit)?;
    let column = it.name.as_deref()?;
    Some(
        json!({"page": sel.page, "visual": sel.visual, "role": it.role, "index": index, "unit": unit,
                "name": named(unit, column, l)}),
    )
}

/// The entries of *Show dates by*; what the one clicked runs.
pub fn menu(ui: &mut Ui, sel: &VisualSel, it: &Item, index: usize, l: Lang) -> Option<Value> {
    let mut out = None;
    ui.menu_button(l.t("Show dates by", "Afficher les dates par"), |ui| {
        ui.set_min_width(120.0);
        for (i, (_, en, fr)) in UNITS.iter().enumerate() {
            if ui.button(l.t(en, fr)).clicked() {
                out = params(sel, it, index, i, l);
                ui.close();
            }
        }
    });
    out
}

/// Asks, once a column, how many moments the axis of the visual shown has.
pub fn ask(app: &mut App, vtype: &str, items: &[Item]) {
    if !chart(vtype) || crate::ribbon::state(app, COMMAND).is_err() {
        return;
    }
    let of = app.source_path();
    if app.panes.moments.of != of {
        app.panes.moments = Moments {
            of,
            ..Moments::default()
        };
    }
    let Some(snap) = app.loaded.as_ref().map(|x| x.snap.clone()) else {
        return;
    };
    for it in items.iter().filter(|i| i.role.eq_ignore_ascii_case("Category")) {
        let Some((table, column, t)) = date_column(Some(&snap), it) else {
            continue;
        };
        let key = (table.to_string(), column.to_string());
        // a table read live would be asked for all of its moments
        if app.panes.moments.counts.contains_key(&key)
            || matches!(
                crate::storage_ui::table_mode(t),
                "directQuery" | "directLake" | "hybrid"
            )
        {
            continue;
        }
        let asked = app.run(
            Call {
                id: "column.values",
                params: json!({"table": table, "column": column, "limit": MANY}),
            },
            Then::Moments(key.0.clone(), key.1.clone()),
        );
        if asked {
            app.panes.moments.counts.insert(key, None);
        }
    }
}

/// The types whose axis the offer is for; a slicer, a table or a map lists or places its dates.
fn chart(vtype: &str) -> bool {
    bicraft_visuals::visual(vtype).is_some_and(|t| {
        let has = |r: &str| t.data_roles.iter().any(|x| x.name.eq_ignore_ascii_case(r));
        has("Category") && has("Y")
    })
}

/// Keeps the answer of [`ask`]: dates without a time are days already.
pub fn answer(app: &mut App, table: String, column: String, r: Result<Value, String>) {
    let timed = |v: &Value| {
        v.as_str()
            .and_then(|x| x.split_once(['T', ' ']))
            .is_some_and(|(_, time)| time.bytes().any(|b| (b'1'..=b'9').contains(&b)))
    };
    let count = r.ok().and_then(|v| {
        let some = v.get("values")?.as_array()?.iter().any(timed);
        v.get("count")?.as_u64().filter(|n| some && *n > MANY)
    });
    app.panes
        .moments
        .counts
        .insert((table, column), Some(count.unwrap_or(0)));
}

/// What the Build pane shows under field `it` of an axis that has too many moments; what the click runs (`Err`: the
/// offer is refused, for the column named).
pub fn offer(
    ui: &mut Ui,
    moments: &Moments,
    sel: &VisualSel,
    it: &Item,
    index: usize,
    l: Lang,
) -> Option<Result<Value, (String, String)>> {
    let key = (it.table.clone()?, it.name.clone()?);
    let n = moments
        .counts
        .get(&key)
        .copied()
        .flatten()
        .filter(|n| *n > MANY)?;
    let t = Tokens::get(ui.ctx());
    let mut out = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(crate::trn!(
                l,
                n,
                ["{n} moment: show by", "{n} different moments: show by"],
                [
                    "{n} moment : afficher par",
                    "{n} moments différents : afficher par"
                ]
            ))
            .font(theme::font(11.0))
            .color(t.text_dim),
        );
        for (i, (unit, en, fr)) in UNITS.iter().enumerate() {
            if matches!(*unit, "day" | "month") && ui.small_button(l.t(en, fr)).clicked() {
                out = params(sel, it, index, i, l).map(Ok);
            }
        }
        if ui
            .small_button(l.t("Keep them", "Les garder"))
            .on_hover_text(l.t(
                "Keep every moment on the axis. The field's menu still has Show dates by.",
                "Garder chaque moment sur l'axe. Le menu du champ a toujours Afficher les dates par.",
            ))
            .clicked()
        {
            out = Some(Err(key));
        }
    });
    out
}

/// Keeps every moment of `table[column]` on the axis: nothing more is offered for it.
pub fn keep(app: &mut App, key: (String, String)) {
    app.panes.moments.counts.insert(key, Some(0));
}
