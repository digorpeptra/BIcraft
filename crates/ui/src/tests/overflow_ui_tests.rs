//! Labels cut in a language longer than English: the pseudo-language (about a third longer, as
//! German is, in brackets) over the ribbon's tabs, the File view, the Options pages and the panes
//! of the Report view. A text of the interface is cut when it was laid out with an ellipsis, or
//! when it runs out of the area it is painted in; the brackets tell it from the report's own names.

use std::collections::BTreeSet;

use egui::Shape;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::backstage_tests::steps;
use super::ribbon_tests::{rich_app_at, select_for, show_ribbon};
use crate::App;
use crate::format_pane::Tab;
use crate::i18n::{Lang, PSEUDO};
use crate::registry::Tab as RTab;
use crate::ribbon;

/// The interface's texts of the last frame that are cut.
fn cut(h: &Harness<'_, App>) -> BTreeSet<String> {
    fn walk(s: &Shape, clip: egui::Rect, out: &mut BTreeSet<String>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            Shape::Text(t) if t.galley.text().contains(['[', ']', '~']) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                let beyond = r.left() < clip.left() - 1.0 || r.right() > clip.right() + 1.0;
                if t.galley.elided || (beyond && r.intersects(clip)) {
                    out.insert(t.galley.text().to_string());
                }
            }
            _ => {}
        }
    }
    let mut out = BTreeSet::new();
    for c in &h.output().shapes {
        walk(&c.shape, c.clip_rect, &mut out);
    }
    out
}

#[test]
fn no_ribbon_label_is_cut_in_a_longer_language() {
    // wide enough for the longest tab: a narrower ribbon scrolls
    let mut h = rich_app_at(PSEUDO, (6000.0, 900.0));
    for tab in ribbon::TABS
        .into_iter()
        .chain([RTab::Format, RTab::Visual, RTab::Table, RTab::Measure])
    {
        if tab.contextual() {
            select_for(&mut h, tab);
        }
        show_ribbon(&mut h, tab);
        let cut = cut(&h);
        assert!(cut.is_empty(), "{tab:?}: {cut:#?}");
    }
}

/// Each pane at its default width, with the card selected: the Build, Format and Analytics tabs.
#[test]
fn no_label_of_the_report_views_panes_is_cut_in_a_longer_language() {
    let mut h = rich_app_at(PSEUDO, (2400.0, 1000.0));
    let app = h.state_mut();
    app.prefs.ribbon_collapsed = true;
    app.prefs.panes.selection = true;
    app.prefs.panes.bookmarks = true;
    app.prefs.panes.sync = true;
    let mut all = BTreeSet::new();
    for tab in [Tab::Build, Tab::Format, Tab::Analytics] {
        select_for(&mut h, RTab::Visual);
        h.state_mut().panes.format.tab = tab;
        steps(&mut h, 4);
        all.extend(cut(&h));
    }
    assert!(all.is_empty(), "{all:#?}");
}

#[test]
fn no_label_of_the_file_view_and_the_options_is_cut_in_a_longer_language() {
    let mut h = rich_app_at(PSEUDO, (1366.0, 860.0));
    h.state_mut().prefs.ribbon_collapsed = true;
    let l = Lang::Pseudo;
    let mut all = BTreeSet::new();
    for page in crate::options_dialog::Page::ALL {
        crate::options_dialog::open(h.state_mut(), page);
        steps(&mut h, 3);
        all.extend(cut(&h).into_iter().map(|c| format!("{page:?}: {c}")));
    }
    h.state_mut().cmd.options = None;
    steps(&mut h, 2);
    h.get_by_label(l.t("File", "Fichier")).click();
    steps(&mut h, 3);
    all.extend(cut(&h));
    assert!(all.is_empty(), "{all:#?}");
}
