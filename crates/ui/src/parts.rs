//! The parts the browser app loads when they are used (`bicraft_parts`, docs/dev/browser-app.md, "Parts loaded when
//! asked for"): asks the
//! shell for the ones wanted, and says in their place that they are coming or that the server
//! could not give them. The desktop app holds every part and asks for none.
//!
//! Role: fetch ui (wasm)

use bicraft_parts::State;
use egui::Ui;

use crate::App;
use crate::i18n::{Lang, tr};

/// Where part `name` is; a native build holds them all.
fn state(name: &str) -> State {
    if cfg!(target_arch = "wasm32") {
        bicraft_parts::state(name)
    } else {
        State::Here(&[])
    }
}

/// Before a frame: asks the shell for the parts wanted since the last one, and says once when the
/// words of the interface's language, or a face with Calibri's widths, cannot be had.
pub(crate) fn follow(app: &mut App, ctx: &egui::Context) {
    for name in bicraft_parts::take_wanted() {
        let Some(load) = &app.shell.load_part else {
            bicraft_parts::provide(&name, None);
            continue;
        };
        let (part, wake) = (name.clone(), ctx.clone());
        load(
            &name,
            Box::new(move |bytes| {
                bicraft_parts::provide(&part, bytes);
                wake.request_repaint();
            }),
        );
    }
    let failed = app.lang.part().is_some_and(|name| state(name) == State::Failed);
    if failed && app.wordless != Some(app.lang) {
        app.wordless = Some(app.lang);
        app.error = Some(no_words(app.lang));
    }
    say_faceless(app, &bicraft_parts::CALIBRI_FACES);
    say_faceless(app, bicraft_parts::OFFICE_FACES.as_flattened());
}

/// Says once that the server could not give one of `faces`: the pages stay in the next face.
fn say_faceless(app: &mut App, faces: &[&str]) {
    if app.faceless
        || !faces
            .iter()
            .any(|f| bicraft_parts::asked(f) == Some(State::Failed))
    {
        return;
    }
    app.faceless = true;
    app.error = Some(
        app.lang
            .t(
                "The server could not give the font with Calibri's widths: text in Calibri is drawn with a wider font. Reload the page to try again.",
                "Le serveur n'a pas pu donner la police aux largeurs de Calibri : le texte en Calibri est dessiné avec une police plus large. Rechargez la page pour réessayer.",
            )
            .to_string(),
    );
}

/// The language is chosen (again): its words are asked for again if they could not be had.
pub(crate) fn choose(app: &mut App) {
    app.wordless = None;
    if let Some(name) = app.lang.part() {
        bicraft_parts::retry(name);
    }
}

/// In English, the language the interface stays in.
fn no_words(lang: Lang) -> String {
    tr!(
        Lang::En,
        "The server could not give the words of the interface in {language}: it stays in English. Choose the language again in Options to try again.",
        "Le serveur n'a pas pu donner les mots de l'interface en {language} : elle reste en anglais. Choisissez de nouveau la langue dans les options pour réessayer.",
        language = lang.name(),
    )
}

/// Whether part `name` is here; until then, a line in its place, with a button to try again when
/// the server could not give it.
pub(crate) fn ready(ui: &mut Ui, l: Lang, name: &str) -> bool {
    notice(ui, l, name, state(name))
}

fn notice(ui: &mut Ui, l: Lang, name: &str, state: State) -> bool {
    match state {
        State::Here(_) => return true,
        State::Loading => {
            ui.label(l.t("Loading from the server…", "Chargement depuis le serveur…"));
        }
        State::Failed => {
            ui.label(l.t(
                "The server could not give this list. Check the connection, then try again.",
                "Le serveur n'a pas pu donner cette liste. Vérifiez la connexion, puis réessayez.",
            ));
            if ui.button(l.t("Try again", "Réessayer")).clicked() {
                bicraft_parts::retry(name);
                ui.ctx().request_repaint();
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::*;
    use crate::shell::{Caps, Shell};

    /// The pages drawn without Calibri's widths say so, once: a message the reader closed stays closed.
    #[test]
    fn a_face_the_server_cannot_give_is_said_once() {
        const FACE: &str = "a-face-for-the-message";
        let shell = Shell::new(Caps::DESKTOP, |_, link| crate::source::spawn(link, |_| {}));
        let mut app = App::new("en-US", shell);
        assert_eq!(bicraft_parts::get(FACE), None);
        say_faceless(&mut app, &[FACE]);
        assert_eq!(app.error, None, "still coming");
        bicraft_parts::provide(FACE, None);
        say_faceless(&mut app, &[FACE]);
        assert!(app.error.take().is_some_and(|e| e.contains("Calibri")));
        say_faceless(&mut app, &[FACE]);
        assert_eq!(app.error, None);
    }

    /// A server that cannot answer: the place of the part says so, and Try again asks again.
    #[test]
    fn a_part_the_server_cannot_give_says_so_and_is_asked_for_again() {
        const PART: &str = "a-list-for-the-notice";
        let shell = Shell::new(Caps::DESKTOP, |_, link| crate::source::spawn(link, |_| {}));
        let mut app = App::new("en-US", shell);
        let asked: Rc<RefCell<Vec<Option<Vec<u8>>>>> = Rc::new(RefCell::new(vec![Some(vec![1]), None]));
        let answers = Rc::clone(&asked);
        app.shell.load_part = Some(Box::new(move |name, found| {
            if name == PART {
                found(answers.borrow_mut().pop().flatten());
            }
        }));
        let mut h = Harness::builder().build_ui_state(
            |ui, app: &mut App| {
                follow(app, ui.ctx());
                if notice(ui, Lang::En, PART, bicraft_parts::state(PART)) {
                    ui.label("the list");
                }
            },
            app,
        );
        h.run();
        h.get_by_label("Try again").click();
        h.run();
        h.get_by_label("the list");
        assert!(asked.borrow().is_empty(), "one request each time");
    }
}
