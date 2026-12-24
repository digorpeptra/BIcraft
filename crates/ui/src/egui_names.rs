//! The names egui itself gives the parts it draws (a window's close button and its edges, a
//! pane's edge, the arrow that rolls a window up), in the app's language: egui names them in
//! English only. They are replaced in the accessibility tree of each frame, before a screen
//! reader gets it.
//! Role: convert accessibility (ui)

use egui::accesskit::Role;
use egui::{Context, FullOutput, Id};

use crate::i18n::Lang;

/// `name`, one of egui's own, in `l`; `None` for a name the app gave.
fn translated(l: Lang, role: Role, name: &str) -> Option<&'static str> {
    Some(match (role, name) {
        (Role::Button, "Close window") => l.t("Close window", "Fermer la fenêtre"),
        (Role::Splitter, "Resize panel") => l.t("Resize panel", "Redimensionner le volet"),
        (Role::Splitter, "Resize window right edge") => l.t(
            "Resize window right edge",
            "Redimensionner la fenêtre, bord droit",
        ),
        (Role::Splitter, "Resize window left edge") => l.t(
            "Resize window left edge",
            "Redimensionner la fenêtre, bord gauche",
        ),
        (Role::Splitter, "Resize window top edge") => l.t(
            "Resize window top edge",
            "Redimensionner la fenêtre, bord supérieur",
        ),
        (Role::Splitter, "Resize window bottom edge") => l.t(
            "Resize window bottom edge",
            "Redimensionner la fenêtre, bord inférieur",
        ),
        (Role::Splitter, "Resize window top-left corner") => l.t(
            "Resize window top-left corner",
            "Redimensionner la fenêtre, coin supérieur gauche",
        ),
        (Role::Splitter, "Resize window top-right corner") => l.t(
            "Resize window top-right corner",
            "Redimensionner la fenêtre, coin supérieur droit",
        ),
        (Role::Splitter, "Resize window bottom-left corner") => l.t(
            "Resize window bottom-left corner",
            "Redimensionner la fenêtre, coin inférieur gauche",
        ),
        (Role::Splitter, "Resize window bottom-right corner") => l.t(
            "Resize window bottom-right corner",
            "Redimensionner la fenêtre, coin inférieur droit",
        ),
        _ => return None,
    })
}

fn lang_id() -> Id {
    Id::unique("bicraft-egui-names")
}

/// Notes the app's language for the names of this frame.
pub fn follow(ctx: &Context, l: Lang) {
    ctx.data_mut(|d| d.insert_temp(lang_id(), l));
}

/// The app's language, as noted for this frame.
pub(crate) fn lang(ctx: &Context) -> Lang {
    ctx.data(|d| d.get_temp::<Lang>(lang_id())).unwrap_or(Lang::En)
}

/// The replacement, an egui plugin ([`crate::App::logic`] adds it).
#[derive(Default)]
pub struct Names;

impl egui::Plugin for Names {
    fn debug_name(&self) -> &'static str {
        "egui's own names in the app's language"
    }

    fn output_hook(&mut self, ctx: &Context, out: &mut FullOutput) {
        let Some(tree) = &mut out.platform_output.accesskit_update else {
            return;
        };
        let l = lang(ctx);
        for (_, n) in &mut tree.nodes {
            if let Some(name) = n.label().and_then(|name| translated(l, n.role(), name)) {
                n.set_label(name);
            }
        }
    }
}
