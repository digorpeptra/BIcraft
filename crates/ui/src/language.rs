//! Choosing the interface's language, in Options and on the start screen: the languages offered
//! under their own names, and, for one no native speaker has read, a line saying so with a link to
//! its file in the public repository.
//!
//! Role: edit language

use egui::{Id, Response, RichText, Ui};

use crate::i18n::Lang;
use crate::theme::{self, Tokens};

/// Where the catalogue files are edited.
const FILES_URL: &str = "https://github.com/digorpeptra/BIcraft/blob/main/crates/ui/lang";

/// The list of the languages; `chosen` is a tag, empty for the system's, whose language is
/// `system`. Gives the tag picked.
pub fn picker(
    ui: &mut Ui,
    id: &str,
    label: &Response,
    l: Lang,
    chosen: &str,
    system: Lang,
) -> (Response, Option<String>) {
    let of_system = crate::tr!(
        l,
        "System language ({name})",
        "Langue du système ({name})",
        name = system.name()
    );
    let current = Lang::find(chosen);
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(Id::unique(id))
        .selected_text(current.map_or(of_system.as_str(), |c| c.name()))
        .width(220.0)
        .show_ui(ui, |ui| {
            if ui.selectable_label(current.is_none(), &of_system).clicked() && current.is_some() {
                picked = Some(String::new());
            }
            for lang in Lang::all() {
                let on = current == Some(lang);
                if ui.selectable_label(on, lang.name()).clicked() && !on {
                    picked = Some(lang.tag().to_string());
                }
            }
        })
        .response
        .labelled_by(label.id);
    (r, picked)
}

/// Under the choice of a language no native speaker has read: that its translation is automatic,
/// in that language and in English, and where to improve it.
pub fn notice(ui: &mut Ui, lang: Lang) {
    if lang.reviewed() {
        return;
    }
    let t = Tokens::get(ui.ctx());
    let [own, english] = [lang, Lang::En].map(|l| {
        l.t(
            "Automatic translation, to be reviewed by a native speaker.",
            "Traduction automatique, à relire par une personne dont c'est la langue maternelle.",
        )
    });
    let both = own != english;
    for line in both.then_some(own).into_iter().chain([english]) {
        ui.add(egui::Label::new(RichText::new(line).font(theme::font(12.5)).color(t.text_dim)).wrap());
    }
    ui.hyperlink_to(
        lang.t("Improve this translation", "Améliorer cette traduction"),
        match lang {
            Lang::File(_) | Lang::Fr => format!("{FILES_URL}/{}.json", lang.tag()),
            _ => FILES_URL.to_string(),
        },
    );
}
