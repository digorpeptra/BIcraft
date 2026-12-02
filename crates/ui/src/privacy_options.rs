//! File › Options and settings › Privacy (the current file): combine data according to each
//! source's privacy level, or ignore the levels. The choice runs `source.firewall
//! {ignore_privacy_levels}` and is read back from the snapshot (`model.ignore_privacy_levels`, the
//! file's option, and `model.ignore_privacy_levels_confirmed`). A file's option to ignore the
//! levels applies only once the user chooses it here in this session: until then the page says the
//! file asks for it and the levels are enforced. The levels themselves are the user's, set in
//! Home › Data source settings ([`crate::source_settings`]).

use egui::{RichText, Ui};
use serde_json::json;

use crate::app::{App, Then};
use crate::theme::{self, Tokens};

/// The command the choice runs.
pub const COMMAND: &str = "source.firewall";

/// The id of the page's output ([`Then::Output`]).
const OUTPUT: &str = "options";

/// The Privacy section of the Options page, when a model is open.
pub fn section(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let Some(asked) = app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.pointer("/model/ignore_privacy_levels"))
        .map(|v| v.as_bool().unwrap_or(false))
    else {
        return;
    };
    let confirmed = app
        .loaded
        .as_ref()
        .and_then(|x| x.snap.pointer("/model/ignore_privacy_levels_confirmed"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let ignored = asked && confirmed;
    ui.label(
        RichText::new(l.t("Privacy", "Confidentialité"))
            .font(theme::bold(16.0))
            .color(t.text),
    );
    ui.label(
        RichText::new(l.t(
            "How this file's queries combine data from sources with different privacy levels. Saved with the file; a file that ignores the levels does so only once you choose it here.",
            "Comment les requêtes de ce fichier combinent des données de sources de niveaux de confidentialité différents. Enregistré avec le fichier ; un fichier qui ignore les niveaux ne le fait qu'une fois ce choix fait ici.",
        ))
        .font(theme::font(12.5))
        .color(t.text_dim),
    );
    let can = crate::ribbon::state(app, COMMAND);
    let mut ignore = ignored;
    ui.add_space(4.0);
    ui.add_enabled_ui(can.is_ok(), |ui| {
        ui.radio_value(
            &mut ignore,
            false,
            l.t(
                "Combine data according to each source's privacy level",
                "Combiner les données selon le niveau de confidentialité de chaque source",
            ),
        );
        ui.radio_value(
            &mut ignore,
            true,
            l.t(
                "Ignore the privacy levels: data of any source may be sent to another source",
                "Ignorer les niveaux de confidentialité : les données d'une source peuvent être envoyées à une autre source",
            ),
        );
    });
    if asked && !confirmed {
        ui.label(
            RichText::new(l.t(
                "⚠ This file asks to ignore the privacy levels. They are still enforced: choose Ignore to confirm it for this session.",
                "⚠ Ce fichier demande d'ignorer les niveaux de confidentialité. Ils restent appliqués : choisissez Ignorer pour le confirmer pour cette session.",
            ))
            .font(theme::font(12.5))
            .color(t.text),
        );
    }
    if let Err(why) = &can {
        ui.label(
            RichText::new(format!("{} {why}", l.t("Unavailable:", "Indisponible :")))
                .font(theme::font(12.5))
                .color(t.text_dim),
        );
    }
    if ignore != ignored {
        app.run(
            crate::actions::Call {
                id: COMMAND,
                params: json!({ "ignore_privacy_levels": ignore }),
            },
            Then::Output(OUTPUT),
        );
    }
    ui.add_space(18.0);
}
