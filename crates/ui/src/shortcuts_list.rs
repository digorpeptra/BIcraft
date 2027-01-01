//! The list of keyboard shortcuts (Shift+?, as Desktop's): the registry's declared shortcuts
//! (each command's chord, the browser's where a browser keeps the registry's), then the window's
//! own navigation keys, searchable by key or by text, every key in the names of the language's
//! keyboards and of the platform ([`crate::chord_label`]: `Strg+Umschalt+P`, `⇧⌘P` on macOS). A dialog: Escape or Close closes it
//! and the focus goes back where it was. Pure view state.

use egui::os::OperatingSystem;
use egui::{Context, Key, RichText};

use crate::App;
use crate::chord_label;
use crate::i18n::Lang;
use crate::registry;
use crate::theme::Tokens;
use crate::widgets;

/// The window's own keys (crate::keyboard, crate::key_tips, the palette): keys, English, French.
/// Keys that act in one place only say where after `@` ([`place`]).
/// `Ctrl` is egui's `command` (Cmd on macOS), `Control` the Control key (crate::chord_label).
const NAVIGATION: &[(&str, &str, &str)] = &[
    ("Ctrl+Shift+P", "Command palette", "Palette de commandes"),
    ("Alt, F10", "Key tips on the ribbon", "Touches d'accès du ruban"),
    ("Shift+?", "This list of shortcuts", "Cette liste de raccourcis"),
    (
        "Shift+F10",
        "Context menu of the focused item",
        "Menu contextuel de l'élément actif",
    ),
    (
        "Menu",
        "Context menu of the focused item",
        "Menu contextuel de l'élément actif",
    ),
    (
        "Ctrl+F6",
        "Next section of the window",
        "Section suivante de la fenêtre",
    ),
    (
        "Ctrl+Shift+F6",
        "Previous section of the window",
        "Section précédente de la fenêtre",
    ),
    ("F6", "Selection pane", "Volet Sélection"),
    (
        "Ctrl+Shift+F",
        "Play pages (then arrows turn the page, Space pauses or goes on, Escape ends)",
        "Défilement des pages (puis les flèches tournent la page, Espace met en pause ou reprend, Échap arrête)",
    ),
    (
        "Tab, Shift+Tab",
        "Next or previous control of the section",
        "Contrôle suivant ou précédent de la section",
    ),
    (
        "Right, Left",
        "Unroll or roll up a tree row",
        "Développer ou réduire une ligne d'arborescence",
    ),
    (
        "Enter, Space",
        "Activate the focused control",
        "Activer le contrôle actif",
    ),
    (
        "Escape",
        "Close the dialog or the menu",
        "Fermer la boîte de dialogue ou le menu",
    ),
    (
        "Alt+Shift+1",
        "Collapse all the tables of the Data pane (on its Model tab, every branch)",
        "Réduire toutes les tables du volet Données (sur son onglet Modèle, toutes les branches)",
    ),
    (
        "Alt+Shift+9",
        "Expand all the tables of the Data pane (on its Model tab, every branch)",
        "Développer toutes les tables du volet Données (sur son onglet Modèle, toutes les branches)",
    ),
    (
        "Tab, Shift+Tab@canvas",
        "Next or previous visual, in the report's tab order",
        "Visuel suivant ou précédent, dans l'ordre de tabulation du rapport",
    ),
    (
        "Arrows@visual",
        "Move the visual (Shift: 10 pixels)",
        "Déplacer le visuel (Maj : 10 pixels)",
    ),
    (
        "Ctrl+Shift+Arrows@visual",
        "Size the visual by 10 pixels",
        "Redimensionner le visuel de 10 pixels",
    ),
    (
        "Left, Right@pane",
        "Widen or narrow the pane",
        "Élargir ou rétrécir le volet",
    ),
    (
        "Escape@visual",
        "Back to the report page",
        "Retour à la page du rapport",
    ),
    (
        "Ctrl+Right",
        "Enter the data points of the selected visual (arrows move, Enter or Space selects, Ctrl+Space adds, Escape clears)",
        "Entrer dans les points de données du visuel sélectionné (flèches pour se déplacer, Entrée ou Espace pour sélectionner, Ctrl+Espace pour ajouter, Échap pour effacer)",
    ),
    (
        "Ctrl+/",
        "Comment or uncomment the selected lines (DAX query view)",
        "Commenter ou décommenter les lignes sélectionnées (vue de requête DAX)",
    ),
    (
        "Ctrl+F",
        "Find in the query (DAX query view)",
        "Rechercher dans la requête (vue de requête DAX)",
    ),
    (
        "Ctrl+H",
        "Find and replace in the query (DAX query view)",
        "Rechercher et remplacer dans la requête (vue de requête DAX)",
    ),
    ("Alt+F", "File view", "Mode Fichier"),
    ("Control+Tab", "Next open file", "Fichier ouvert suivant"),
];

/// Where the keys of [`NAVIGATION`] marked `@place` act.
fn place(name: &str, l: Lang) -> &'static str {
    match name {
        "canvas" => l.t("report canvas", "canevas du rapport"),
        "visual" => l.t("focused visual", "visuel actif"),
        _ => l.t("handle of a pane", "poignée d'un volet"),
    }
}

/// Declared keys as the list shows them: `Tab, Umschalt+Tab (Zeichenbereich des Berichts)`.
fn shown_keys(declared: &str, l: Lang, os: OperatingSystem) -> String {
    match declared.split_once('@') {
        Some((k, at)) => crate::tr!(
            l,
            "{keys} ({place})",
            "{keys} ({place})",
            keys = chord_label::keys(k, l, os),
            place = place(at, l)
        ),
        None => chord_label::keys(declared, l, os),
    }
}

/// A row of the list: its keys, what they do.
pub type Row = (String, String);

/// The open list: its search text.
#[derive(Debug, Default)]
pub struct List {
    pub query: String,
}

/// The rows the list shows for `query`: (keys, what they do), the registry's first, the keys in
/// `os`'s names. A row matches when its keys (as shown or as declared) or its text hold the query
/// (case ignored).
pub fn rows(l: Lang, browser: bool, query: &str, os: OperatingSystem) -> (Vec<Row>, Vec<Row>) {
    let q = bicraft_env::letters::searched(query.trim());
    let has = |s: &str| bicraft_env::letters::searched(s).contains(&q);
    let row = |k: &str, t: &str| -> Option<Row> {
        let shown = (shown_keys(k, l, os), chord_label::label(t, os));
        (q.is_empty() || has(k) || has(&shown.0) || has(&shown.1)).then_some(shown)
    };
    let commands = registry::COMMANDS
        .iter()
        .filter_map(|c| row(c.shortcut_for(browser)?, c.text(l)))
        .collect();
    // Firefox keeps the first row's keys for a private window (crate::palette)
    let also = browser.then_some(("Alt+Q", "Command palette", "Palette de commandes"));
    let navigation = NAVIGATION
        .iter()
        .take(1)
        .chain(&also)
        .chain(NAVIGATION.iter().skip(1))
        .filter_map(|(k, en, fr)| row(k, l.t(en, fr)))
        .collect();
    (commands, navigation)
}

/// Shift+? (a `?` typed outside a text field, no dialog open) opens the list.
pub fn keys(app: &mut App, ctx: &Context) {
    if app.keyboard.shortcuts.is_some() || app.keyboard.in_dialog() || ctx.text_edit_focused() {
        return;
    }
    let hit = ctx.input(|i| {
        i.key_pressed(Key::Questionmark)
            || i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Text(t) if t == "?"))
    });
    if hit {
        ctx.input_mut(|i| {
            i.events
                .retain(|e| !matches!(e, egui::Event::Text(t) if t == "?"));
        });
        app.keyboard.shortcuts = Some(List::default());
        app.keyboard.keyboard = true;
    }
}

/// Draws the list while it is open.
pub fn show(app: &mut App, ctx: &Context) {
    let Some(mut list) = app.keyboard.shortcuts.take() else {
        return;
    };
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let (commands, navigation) = rows(l, app.caps().reserved_keys, &list.query, ctx.os());
    let mut open = true;
    let mut close = false;
    egui::Window::new(l.t("Keyboard shortcuts", "Raccourcis clavier"))
        .id(egui::Id::unique("bicraft-shortcuts"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 520.0);
            let before = list.query.clone();
            let name = l.t("Search shortcuts", "Rechercher un raccourci");
            let edit = ui.add(
                crate::text_box::TextEdit::singleline(&mut list.query)
                    .hint_text(name)
                    .desired_width(f32::INFINITY),
            );
            edit.widget_info(|| egui::WidgetInfo::text_edit(true, &before, &list.query, name));
            edit.accessible_name(name);
            ui.add_space(4.0);
            widgets::dialog_body(ui, "bicraft-shortcuts-body", |ui| {
                for (head, rows, grid) in [
                    (
                        l.t("Commands", "Commandes"),
                        &commands,
                        "bicraft-shortcuts-commands",
                    ),
                    (
                        l.t("Navigation", "Navigation"),
                        &navigation,
                        "bicraft-shortcuts-navigation",
                    ),
                ] {
                    if rows.is_empty() {
                        continue;
                    }
                    ui.label(RichText::new(head).font(crate::theme::bold(13.0)));
                    egui::Grid::new(grid)
                        .num_columns(2)
                        .spacing([16.0, 4.0])
                        // both lists put their second column at the same place; long
                        // descriptions wrap instead of widening the window past the screen
                        .min_col_width(180.0)
                        .max_col_width(320.0)
                        .show(ui, |ui| {
                            for (k, what) in rows {
                                ui.add(egui::Label::new(RichText::new(k).monospace().color(t.text)).wrap());
                                ui.add(egui::Label::new(RichText::new(what).color(t.text)).wrap());
                                ui.end_row();
                            }
                        });
                    ui.add_space(6.0);
                }
                if commands.is_empty() && navigation.is_empty() {
                    ui.label(
                        RichText::new(l.t("No shortcut matches", "Aucun raccourci ne correspond"))
                            .color(t.text_dim),
                    );
                }
            });
            let footer = widgets::dialog_footer(ui, None, l.t("Close", "Fermer"), |_| {});
            close |= footer.cancel.clicked();
        });
    if !open || close || ctx.input(|i| i.key_pressed(Key::Escape)) {
        return;
    }
    app.keyboard.shortcuts = Some(list);
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN: OperatingSystem = OperatingSystem::Windows;

    #[test]
    fn the_list_holds_the_registrys_shortcuts_and_filters() {
        let (cmds, nav) = rows(Lang::En, false, "", WIN);
        let declared = registry::COMMANDS.iter().filter(|c| c.shortcut.is_some()).count();
        assert_eq!(cmds.len(), declared);
        assert!(cmds.iter().any(|(k, t)| k == "Ctrl+Z" && t == "Undo"), "{cmds:?}");
        assert!(nav.iter().any(|(k, _)| k == "Shift+F10"));
        assert!(nav.iter().any(|(k, _)| k == "Menu"));
        // collapse and expand all the tables
        let (_, nav) = rows(Lang::En, false, "alt+shift+", WIN);
        assert_eq!(nav.len(), 2, "{nav:?}");
        // the browser's chord
        let (cmds, _) = rows(Lang::En, true, "alt+n", WIN);
        assert_eq!(cmds.len(), 1, "{cmds:?}");
        // French text, searched by text
        let (cmds, nav) = rows(Lang::Fr, false, "annuler", WIN);
        assert!(cmds.iter().any(|(k, _)| k == "Ctrl+Z"), "{cmds:?}");
        assert!(nav.is_empty());
        let (cmds, nav) = rows(Lang::En, false, "zzzz", WIN);
        assert!(cmds.is_empty() && nav.is_empty());
    }

    /// The keys are those of the language's keyboards, as in its sentences: no `Shift` in German,
    /// and the place where they act is translated too.
    #[test]
    fn the_keys_are_named_in_the_language() {
        let l = Lang::from_tag("de");
        let (cmds, nav) = rows(l, false, "", WIN);
        for (k, _) in cmds.iter().chain(&nav) {
            for word in ["Ctrl", "Shift", "Delete", "Escape", "(focused", "Arrows"] {
                assert!(!k.contains(word), "{k}");
            }
        }
        assert!(cmds.iter().any(|(k, _)| k == "Strg+Z"), "{cmds:?}");
        // found by the keys as they are shown
        let (cmds, _) = rows(l, false, "strg+umschalt+s", WIN);
        assert_eq!(cmds.len(), 1, "{cmds:?}");
    }

    /// On macOS every key of the list, and every hint in its text, reads in the system's names:
    /// no row says `Ctrl`, `Control` or `Maj`, and the palette's chord is `⇧⌘P`.
    #[test]
    fn on_macos_no_row_says_ctrl() {
        for (l, browser) in [(Lang::En, false), (Lang::Fr, false), (Lang::En, true)] {
            let (cmds, nav) = rows(l, browser, "", OperatingSystem::Mac);
            assert!(!cmds.is_empty() && !nav.is_empty());
            for (k, t) in cmds.iter().chain(&nav) {
                for word in ["Ctrl", "Control", "Maj+", "Shift+", "Alt+"] {
                    assert!(!k.contains(word) && !t.contains(word), "{k} | {t}");
                }
            }
            assert!(nav.iter().any(|(k, _)| k == "⇧⌘P"), "{nav:?}");
            assert!(nav.iter().any(|(k, _)| k == "⌃Tab"), "{nav:?}");
        }
        let (cmds, _) = rows(Lang::En, false, "undo", OperatingSystem::Mac);
        assert!(cmds.iter().any(|(k, _)| k == "⌘Z"), "{cmds:?}");
        // searched by the declared chord too
        let (cmds, _) = rows(Lang::En, false, "ctrl+z", OperatingSystem::Mac);
        assert!(cmds.iter().any(|(k, _)| k == "⌘Z"), "{cmds:?}");
    }
}
