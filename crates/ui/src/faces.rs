//! Text in characters the bundled faces lack (Chinese, Japanese, Korean, Thai, Hindi, Arabic,
//! Hebrew…): the shell looks for a face, away from the window's thread and only once a text needs
//! one ([`crate::shell::FindFaces`]: the system's fonts on the desktop, the server's in the
//! browser), and the report pages and the app's own text draw with the same one. Until it comes,
//! or without one, such characters are boxes; the status line says once what to do about them, and
//! once that text written from right to left is not reordered (docs/gaps.md G254).
//!
//! Role: find font

use std::sync::Arc;

use bicraft_render::fallback::{Fallback, FoundFace, right_to_left};
use egui::epaint::text::{FallbackRequest, FontInsert, FontPriority, FontProvider, InsertFontFamily};
use egui::{FontData, FontFamily};

use crate::App;
use crate::i18n::{Lang, tr};
use crate::shell::Shell;

/// Characters named in the message about boxes.
const NAMED: usize = 5;

/// The faces found so far; nothing without the shell's [`crate::shell::FindFaces`].
#[derive(Default)]
pub struct Faces {
    found: Option<Arc<Fallback>>,
    /// The generation the app's own text draws with.
    installed: Option<u64>,
    /// The message about characters without a face was given.
    told: bool,
    /// The message about text written from right to left was given.
    told_order: bool,
    /// Languages of the interface whose letters no face has.
    unreadable: Vec<Lang>,
}

impl Faces {
    pub fn new(shell: &Shell) -> Faces {
        Faces {
            found: shell.find_faces.as_ref().map(|_| Fallback::new()),
            ..Faces::default()
        }
    }

    /// The faces, for a [`bicraft_render::FontBook`].
    pub fn shared(&self) -> Option<Arc<Fallback>> {
        self.found.clone()
    }

    /// [`Fallback::generation`] (0 without faces).
    pub fn generation(&self) -> u64 {
        self.found.as_ref().map_or(0, |f| f.generation())
    }

    /// Whether a face is being looked for.
    pub fn pending(&self) -> bool {
        self.found.as_ref().is_some_and(|f| f.pending())
    }
}

/// The faces found, for the app's own text.
struct Provider(Arc<Fallback>);

fn insert(face: &FoundFace, family: &FontFamily) -> FontInsert {
    FontInsert {
        name: face.name.clone(),
        data: FontData::from_blob(face.data.clone(), face.index),
        families: vec![InsertFontFamily {
            family: family.clone(),
            priority: FontPriority::Lowest,
        }],
    }
}

impl FontProvider for Provider {
    fn fonts_for_family(&self, family: &FontFamily) -> Vec<FontInsert> {
        self.0.faces().iter().map(|f| insert(f, family)).collect()
    }

    /// Notes the character as wanted; its face comes with the next generation.
    fn font_for(&self, request: &FallbackRequest<'_>) -> Option<FontInsert> {
        let face = self.0.face(request.cluster.chars().next()?)?;
        Some(insert(&face, request.family))
    }
}

/// Before a frame: the languages that choose a face, the characters the last frame wanted, and
/// the faces found since.
pub(crate) fn follow(app: &mut App, ctx: &egui::Context) {
    let (Some(found), Some(finder)) = (app.faces.shared(), app.shell.find_faces.as_ref()) else {
        return;
    };
    let culture = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/culture"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    found.set_languages(&[culture, &app.ui_tag]);
    if let Some(ask) = found.take() {
        if !app.faces.told_order && ask.chars.iter().any(|c| right_to_left(*c)) {
            app.faces.told_order = true;
            app.status = app
                .lang
                .t(
                    "Text written from right to left is not reordered yet: its words, and the numbers or other text beside it, can be in the wrong order.",
                    "Le texte écrit de droite à gauche n'est pas encore réordonné : ses mots, et les nombres ou l'autre texte à côté, peuvent être dans le mauvais ordre.",
                )
                .to_string();
        }
        let (to, asked, wake) = (Arc::clone(&found), ask.clone(), ctx.clone());
        let given = Box::new(move |answer| {
            to.provide(&asked, answer);
            wake.request_repaint();
        });
        (finder.find)(ask, given);
    }
    let on_server = finder.on_server;
    let generation = found.generation();
    if app.faces.installed != Some(generation) {
        app.faces.installed = Some(generation);
        ctx.set_font_providers(vec![Arc::new(Provider(Arc::clone(&found)))]);
        app.drill.tip_tex = None;
    }
    let without = found.unresolved();
    let letters = app.lang.letters();
    if app.lang.needs_face()
        && without.iter().any(|c| letters.contains(*c))
        && !app.faces.unreadable.contains(&app.lang)
    {
        app.faces.unreadable.push(app.lang);
    }
    // nobody could read such an interface, nor find the way back in it: English (the setting
    // stays, for when a font is there)
    if app.faces.unreadable.contains(&app.lang) {
        app.lang = Lang::En;
    }
    if !without.is_empty() && !app.faces.told {
        app.faces.told = true;
        let some: Vec<String> = without.iter().take(NAMED).map(char::to_string).collect();
        let some = some.join(" ");
        app.status = if on_server {
            tr!(
                app.lang,
                "The server has no font for some characters, drawn as boxes: {letters}. Start it with --font-dir and a folder of fonts that have them.",
                "Le serveur n'a pas de police pour certains caractères, dessinés comme des cadres : {letters}. Démarrez-le avec --font-dir et un dossier de polices qui les contiennent.",
                letters = some,
            )
        } else {
            tr!(
                app.lang,
                "No installed font has some characters, drawn as boxes: {letters}. Install a font for their language, then restart BIcraft.",
                "Aucune police installée n'a certains caractères, dessinés comme des cadres : {letters}. Installez une police pour leur langue, puis redémarrez BIcraft.",
                letters = some,
            )
        };
    }
}

/// After a frame: another one when its text wanted characters nobody looks for yet.
pub(crate) fn after(app: &App, ctx: &egui::Context) {
    if app.faces.found.as_ref().is_some_and(|f| f.waiting()) {
        ctx.request_repaint();
    }
}
