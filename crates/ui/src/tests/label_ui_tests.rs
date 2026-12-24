//! What a control shows is what a screen reader and voice control call it: over the dialogs, the
//! views and the panes, the name of each button, check box and tab starts with the text painted
//! on it (WCAG 2.5.3, Label in Name), and is in the interface's language (read in the
//! pseudo-language, whose brackets tell a translated text from one left in English).
//! Role: check label accessibility (ui)

use std::collections::{BTreeMap, BTreeSet};

use egui::{Rect, Role, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;

use super::backstage_tests::steps;
use super::contrast_ui_tests::flat;
use super::dialog_footer_ui_tests::{dialogs, reset, select_chart, shop};
use super::shop_snapshot;
use crate::App;
use crate::app::Tab;
use crate::i18n::PSEUDO;

/// The letters and digits of `s`, lower case: marks, icons' glyphs and ellipses left out.
fn plain(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The controls of the last frame: role, name, value, rectangle.
fn controls(h: &Harness<'_, App>) -> Vec<(Role, String, Rect)> {
    let page = h.state().placed.map(|p| p.rect);
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let a = n.accesskit_node();
            let role = a.role();
            let wanted = matches!(
                role,
                Role::Button | Role::CheckBox | Role::RadioButton | Role::Link | Role::Tab | Role::MenuItem
            );
            (wanted && a.raw_bounds().is_some()).then(|| (role, a.label().unwrap_or_default(), n.rect()))
        })
        // what the report draws has the report's words
        .filter(|(_, _, r)| page.is_none_or(|p| !p.contains(r.center())))
        .collect()
}

/// The controls whose name does not start with the first text painted on them.
fn differ(h: &Harness<'_, App>) -> BTreeSet<String> {
    let shapes = flat(h);
    // a window or a menu painted later over a text hides it
    let covered = |i: usize, r: Rect| {
        shapes.iter().skip(i + 1).any(|(clip, s)| {
            matches!(s, Shape::Rect(x) if x.fill.a() == 255 && x.rect.contains_rect(r))
                && clip.contains(r.center())
        })
    };
    let texts: Vec<(Rect, String, bool)> = shapes
        .iter()
        .enumerate()
        .filter_map(|(i, (clip, s))| {
            let Shape::Text(t) = s else { return None };
            let r = t.galley.rect.translate(t.pos.to_vec2());
            clip.contains(r.center())
                .then(|| (r, t.galley.text().to_string(), covered(i, r)))
        })
        .collect();
    let all = controls(h);
    let mut out = BTreeSet::new();
    for (role, name, r) in &all {
        // a row that holds other controls shows their texts too
        if all.iter().any(|(_, _, x)| x != r && r.contains_rect(*x)) {
            continue;
        }
        let on: Vec<_> = texts
            .iter()
            .filter(|(x, t, _)| r.expand(1.0).contains_rect(*x) && plain(t).len() > 1)
            .collect();
        // under a dialog, or partly
        if on.iter().any(|(_, _, hidden)| *hidden) {
            continue;
        }
        let first = on
            .iter()
            .min_by(|(a, ..), (b, ..)| a.top().total_cmp(&b.top()).then(a.left().total_cmp(&b.left())));
        if let Some((_, shown, _)) = first
            && !plain(name).starts_with(&plain(shown))
        {
            out.insert(format!("{role:?} {name:?} shows {shown:?}"));
        }
    }
    out
}

/// The names left in English in the pseudo-language: letters outside its brackets.
fn english(h: &Harness<'_, App>) -> BTreeSet<String> {
    controls(h)
        .into_iter()
        .filter(|(_, n, _)| !n.contains(['[', ']', '~']) && plain(n).len() > 2)
        .map(|(role, n, _)| format!("{role:?} {n:?}"))
        .collect()
}

/// Runs `look` over the dialogs, the views and the panes in `lang`.
fn walk(lang: &str, look: fn(&Harness<'_, App>) -> BTreeSet<String>) -> BTreeSet<String> {
    let loaded = shop_snapshot();
    // each with the first surface that shows it
    let mut out = BTreeMap::new();
    let mut note = |h: &Harness<'_, App>, what: &str| {
        for x in look(h) {
            out.entry(x).or_insert_with(|| what.to_string());
        }
    };
    let mut h = shop(lang, &loaded, (1800.0, 1000.0));
    for d in dialogs() {
        (d.open)(h.state_mut());
        steps(&mut h, 6);
        note(&h, d.name);
        reset(&mut h, &loaded);
    }
    for tab in [Tab::Report, Tab::Data, Tab::Model, Tab::Query, Tab::Tmdl] {
        h.state_mut().show_tab(tab);
        steps(&mut h, 4);
        note(&h, &format!("{tab:?} view"));
    }
    h.state_mut().show_tab(Tab::Report);
    select_chart(h.state_mut());
    let p = &mut h.state_mut().prefs.panes;
    (p.selection, p.bookmarks, p.sync) = (true, true, true);
    for tab in [
        crate::format_pane::Tab::Build,
        crate::format_pane::Tab::Format,
        crate::format_pane::Tab::Analytics,
    ] {
        h.state_mut().panes.format.tab = tab;
        steps(&mut h, 4);
        note(&h, &format!("{tab:?} tab"));
    }
    for tab in crate::ribbon::TABS {
        h.state_mut().ribbon_tab = tab;
        steps(&mut h, 4);
        note(&h, &format!("{tab:?} ribbon"));
    }
    out.into_iter().map(|(x, at)| format!("{x}  [{at}]")).collect()
}

#[test]
fn a_controls_name_starts_with_what_it_shows() {
    for lang in ["en-US", "fr-FR"] {
        let found = walk(lang, differ);
        assert!(found.is_empty(), "{lang}: {found:#?}");
    }
}

#[test]
fn a_controls_name_is_in_the_interfaces_language() {
    // the report's and the model's own names, the visual packs' brand, and the lists of proper
    // names: the services of Get data, the icons, the report templates of the File view
    let own = [
        "\"Broken\"",
        "\"Page 1\"",
        "\"Sales\"",
        "\"Shop\"",
        "\"shop.pbip\"",
        "\"BIcraft ",
        "[Get data]",
        "[Icons]",
        "[New project]",
    ];
    let found: Vec<String> = walk(PSEUDO, english)
        .into_iter()
        .filter(|x| !own.iter().any(|o| x.contains(o)))
        .collect();
    assert!(found.is_empty(), "{found:#?}");
}
