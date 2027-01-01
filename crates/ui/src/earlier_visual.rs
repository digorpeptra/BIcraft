//! What the Format pane says of one of BIcraft's visuals whose package in the report is an earlier version: Power
//! BI draws with that one, so the settings that came later have no effect there, nor on the page here. A button
//! brings the report's visuals to this version (`report.update_visuals`).
//!
//! Role: describe visual (ui)

use egui::Ui;
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::theme::Tokens;

const COMMAND: &str = "report.update_visuals";
/// Most settings named.
const MAX_NAMED: usize = 4;

/// The names of the settings `ids` (`object.property`) on their cards, in the language of the window.
fn names(ids: &[&str], cards: &[Value], l: Lang) -> String {
    let name = |id: &&str| {
        let (object, prop) = id.split_once('.')?;
        let is = |v: &&Value, k: &str, name: &str| v.get(k).and_then(Value::as_str) == Some(name);
        let card = cards.iter().find(|c| is(c, "object", object))?;
        let row = card
            .get("props")?
            .as_array()?
            .iter()
            .find(|p| is(p, "name", prop))?;
        Some(crate::pack_cards::word(row, l).to_string()).filter(|w| !w.is_empty())
    };
    let mut out: Vec<String> = ids
        .iter()
        .take(MAX_NAMED)
        .map(|id| name(id).unwrap_or_else(|| (*id).to_string()))
        .collect();
    if ids.len() > MAX_NAMED {
        out.push("…".into());
    }
    out.join(", ")
}

/// The sentence for the snapshot's `earlier_version` of a visual.
fn text(e: &Value, cards: &[Value], l: Lang) -> Option<String> {
    let version = e.get("version")?.as_str()?;
    let lost: Vec<&str> = e
        .get("without_effect")?
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    Some(if lost.is_empty() {
        crate::tr!(
            l,
            "This report holds an earlier version of the visual ({version}): Power BI draws with that one.",
            "Ce rapport contient une version antérieure du visuel ({version}) : Power BI dessine avec elle.",
            version = version
        )
    } else {
        crate::tr!(
            l,
            "Without effect, because this report holds an earlier version of the visual ({version}): {names}.",
            "Sans effet, car ce rapport contient une version antérieure du visuel ({version}) : {names}.",
            version = version,
            names = names(&lost, cards, l)
        )
    })
}

/// The note over the cards of visual `v`, and its button; nothing for a visual of this version.
pub fn note(app: &mut App, ui: &mut Ui, v: &Value) {
    let Some(e) = v.get("earlier_version") else {
        return;
    };
    let cards = crate::pack_cards::cards_of(v).unwrap_or_default();
    let l = app.lang;
    let Some(text) = text(e, &cards, l) else {
        return;
    };
    let t = Tokens::of(app.prefs.theme);
    ui.label(egui::RichText::new(format!("⚠ {text}")).color(t.text));
    let state = crate::ribbon::state(app, COMMAND);
    let button = ui
        .add_enabled(
            state.is_ok(),
            egui::Button::new(l.t("Update BIcraft's visuals", "Mettre à jour les visuels BIcraft")),
        )
        .on_hover_text(l.t(
            "Every BIcraft visual of the report goes to the version of this program; it keeps its settings, and may look different. One undo step",
            "Chaque visuel BIcraft du rapport passe à la version de ce programme ; il garde ses réglages, et peut changer d'aspect. Une seule étape d'annulation",
        ));
    let button = match state {
        Ok(()) => button,
        Err(why) => button.on_disabled_hover_text(why),
    };
    if button.clicked() {
        app.run(
            Call {
                id: COMMAND,
                params: json!({}),
            },
            Then::Nothing,
        );
    }
    ui.add_space(4.0);
}
