//! The contrast of what the app draws, in the three themes: every text on the colour under it
//! (4.5:1), and the outline or the fill of every field, list and check box on what surrounds it
//! (3:1), and every icon in its ink (3:1), over the views, the panes, the ribbon and the dialogs. The pairs are the ones on screen,
//! read back from the shapes of a frame, so a new pair of tokens is measured by being used.
//! Greyed controls are left out, as WCAG does (1.4.3, 1.4.11: "inactive user interface
//! component"), and what the report draws, whose colours are the report's.
//! Role: check contrast (ui)

use std::collections::BTreeMap;

use egui::epaint::text::ByteRangeExt as _;
use egui::epaint::{RectShape, TextShape};
use egui::{Color32, Pos2, Rect, Role, Shape, TextureId, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::dax_query_ui_tests::{type_query, view};
use super::dialog_footer_ui_tests::{dialogs, reset, select_chart, shop};
use super::shop_snapshot;
use crate::App;
use crate::app::Tab;
use crate::theme::{Brightness, contrast};

pub(super) const THEMES: [Brightness; 3] = [Brightness::Light, Brightness::Dark, Brightness::HighContrast];

/// `over` painted on `under`.
fn blend(under: Color32, over: Color32) -> Color32 {
    let a = 255 - u32::from(over.a());
    let ch = |u: u8, o: u8| u8::try_from((u32::from(u) * a / 255 + u32::from(o)).min(255)).unwrap_or(255);
    Color32::from_rgb(
        ch(under.r(), over.r()),
        ch(under.g(), over.g()),
        ch(under.b(), over.b()),
    )
}

/// The shapes of the last frame, one level deep, each with its clip.
pub(super) fn flat(h: &Harness<'_, App>) -> Vec<(Rect, Shape)> {
    fn walk(clip: Rect, s: &Shape, out: &mut Vec<(Rect, Shape)>) {
        match s {
            Shape::Vec(v) => v.iter().for_each(|s| walk(clip, s, out)),
            Shape::Noop => {}
            s => out.push((clip, s.clone())),
        }
    }
    let mut out = Vec::new();
    for c in &h.output().shapes {
        walk(c.clip_rect, &c.shape, &mut out);
    }
    out
}

/// The colour at `p` under shape `before`; `None` over a picture or a gradient.
fn under(shapes: &[(Rect, Shape)], before: usize, p: Pos2) -> Option<Color32> {
    let mut at = Some(Color32::BLACK);
    for (clip, s) in shapes.iter().take(before).filter(|(c, _)| c.contains(p)) {
        let _ = clip;
        match s {
            Shape::Rect(r) if r.rect.contains(p) && r.blur_width == 0.0 => {
                if r.brush.is_some() {
                    at = None;
                } else if r.fill.a() == 255 {
                    at = Some(r.fill);
                } else {
                    at = at.map(|u| blend(u, r.fill));
                }
            }
            Shape::Circle(c) if c.center.distance(p) < c.radius && c.fill.a() > 0 => {
                at = at.map(|u| blend(u, c.fill));
            }
            // the page's picture; a font's meshes are its letters
            Shape::Mesh(m)
                if (m.texture_id != TextureId::default() || m.vertices.len() > 3)
                    && m.calc_bounds().contains(p) =>
            {
                at = None;
            }
            _ => {}
        }
    }
    at
}

/// Where `n` is; `None` for a node without a place of its own.
fn place(n: &egui_kittest::Node<'_>) -> Option<Rect> {
    n.accesskit_node().raw_bounds().map(|_| n.rect())
}

/// The rectangles of the greyed controls.
fn greyed(h: &Harness<'_, App>) -> Vec<Rect> {
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().is_disabled())
        .filter_map(|n| place(&n))
        .map(|r| r.expand(2.0))
        .collect()
}

fn hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// The colours of `t`'s letters.
fn inks(t: &TextShape, on: Color32) -> Vec<Color32> {
    let full = |c: Color32| {
        let c = t.override_text_color.unwrap_or(c);
        let c = if c == Color32::PLACEHOLDER {
            t.fallback_color
        } else {
            c
        };
        blend(on, c.gamma_multiply(t.opacity_factor))
    };
    let mut out: Vec<Color32> = t
        .galley
        .job
        .sections
        .iter()
        .filter(|s| {
            let r = s.byte_range.as_usize();
            t.galley.job.text.get(r).is_some_and(|x| !x.trim().is_empty())
        })
        .map(|s| full(s.format.color))
        .collect();
    out.sort_by_key(|c| c.to_array());
    out.dedup();
    out
}

/// The pairs of the last frame below their contrast: the pair, and where it was first seen.
pub(super) fn low(h: &Harness<'_, App>) -> BTreeMap<String, String> {
    let mut shapes = flat(h);
    // the panel the harness puts under the app: a window and a browser have none, and what the app
    // leaves see-through there is on their near black
    let first = shapes.iter().position(|(_, s)| matches!(s, Shape::Rect(_)));
    if let Some(i) = first {
        drop(shapes.remove(i));
    }
    let off = greyed(h);
    let page = h.state().placed.map(|p| p.rect);
    let mut out = BTreeMap::new();
    for (i, (clip, s)) in shapes.iter().enumerate() {
        let Shape::Text(t) = s else { continue };
        let r = t.galley.rect.translate(t.pos.to_vec2()).intersect(*clip);
        if t.angle != 0.0 || !r.is_positive() || r.width() < 3.0 || r.height() < 5.0 {
            continue;
        }
        let p = pos2(r.left() + 1.5, r.center().y);
        if off.iter().any(|d| d.contains(r.center())) {
            continue;
        }
        let Some(bg) = under(&shapes, i, p) else { continue };
        for ink in inks(t, bg) {
            let c = contrast(ink, bg);
            if c < 4.5 {
                out.entry(format!("{} on {}: {c:.2}:1", hex(ink), hex(bg)))
                    .or_insert_with(|| {
                        format!(
                            "{:?} at {p:?}",
                            t.galley.text().chars().take(40).collect::<String>()
                        )
                    });
            }
        }
    }
    // an icon, in its ink, on what is under it (3:1, as what a control is drawn with)
    for i in crate::icons::noted::last(&h.ctx) {
        let c = i.rect.center();
        if i.disabled || !i.seen.contains(c) || off.iter().any(|d| d.contains(c)) {
            continue;
        }
        let drawn = |(_, s): &(Rect, Shape)| {
            matches!(
                s,
                Shape::Mesh(_) | Shape::Path(_) | Shape::Circle(_) | Shape::LineSegment { .. }
            ) && i.rect.expand(2.0).contains_rect(s.visual_bounding_rect())
                && s.visual_bounding_rect().is_positive()
        };
        let Some(bg) = shapes.iter().position(drawn).and_then(|at| under(&shapes, at, c)) else {
            continue;
        };
        let ratio = contrast(blend(bg, i.ink), bg);
        if ratio < 3.0 {
            out.entry(format!("icon {} on {}: {ratio:.2}:1", hex(i.ink), hex(bg)))
                .or_insert_with(|| format!("an icon at {:?}", i.rect));
        }
    }
    for n in h.root().children_recursive() {
        let a = n.accesskit_node();
        let Some(r) = place(&n) else { continue };
        let field = matches!(
            a.role(),
            Role::TextInput | Role::MultilineTextInput | Role::ComboBox | Role::CheckBox | Role::RadioButton
        );
        // a slicer's items are drawn by the report; the DAX query view's and the TMDL view's
        // editors are the view itself, a caret in it, not a box among others
        let l = h.state().lang;
        let editors = [l.t("DAX query", "Requête DAX"), l.t("TMDL script", "Script TMDL")];
        if a.label().is_some_and(|x| editors.contains(&x.as_str())) {
            continue;
        }
        if !field || a.is_disabled() || page.is_some_and(|p| p.contains(r.center())) {
            continue;
        }
        // a control scrolled half out of sight, or under a menu
        let seen = h.ctx.viewport(|v| {
            let all = v.prev_pass.widgets.layers().flat_map(|(_, w)| w.iter());
            all.filter(|w| w.id.value() == a.locate().0.0)
                .any(|w| w.interact_rect.expand(1.5).contains_rect(w.rect))
        });
        if !seen
            || h.ctx
                .layer_id_at(r.center())
                .is_some_and(|l| l.order == egui::Order::Foreground)
        {
            continue;
        }
        let Some((best, bg)) = mark(&shapes, r) else {
            continue;
        };
        if best < 3.0 {
            out.entry(format!("{:?} on {}: {best:.2}:1", a.role(), hex(bg)))
                .or_insert_with(|| format!("{:?} at {r:?}", a.label()));
        }
    }
    out
}

/// How well the control in `r` stands out: the best contrast of a box's outline or fill (or a
/// radio button's circle) drawn in it, with what is just outside `r`. `None` when it is cut or
/// out of sight, or over a picture.
fn mark(shapes: &[(Rect, Shape)], r: Rect) -> Option<(f32, Color32)> {
    // (a box that scrolls keeps a scroll bar's room at its right, inside its outline)
    let mut around = r.expand(5.0);
    around.max.x += 14.0;
    let inside = |b: Rect| around.contains_rect(b) && b.height() > 7.0 && b.width() > 7.0;
    let mut best: Option<(f32, Color32)> = None;
    for (i, (clip, s)) in shapes.iter().enumerate() {
        let (b, fill, stroke) = match s {
            Shape::Rect(RectShape {
                rect, fill, stroke, ..
            }) => (*rect, *fill, *stroke),
            Shape::Circle(c) => (
                Rect::from_center_size(c.center, egui::Vec2::splat(c.radius * 2.0)),
                c.fill,
                c.stroke,
            ),
            _ => continue,
        };
        if !inside(b) || !clip.contains_rect(b.shrink(1.0)) {
            continue;
        }
        let bg = under(shapes, i, pos2(b.left() - 1.5, b.center().y))?;
        let line = if stroke.width > 0.0 {
            blend(bg, stroke.color)
        } else {
            bg
        };
        let c = contrast(line, bg).max(contrast(blend(bg, fill), bg));
        if best.is_none_or(|(x, _)| c > x) {
            best = Some((c, bg));
        }
    }
    best
}

/// Draws a few frames without the fades, then notes the pairs too low under `what`.
fn look(h: &mut Harness<'_, App>, what: &str, all: &mut BTreeMap<String, String>) {
    h.ctx.all_styles_mut(|s| s.animation_time = 0.0);
    for _ in 0..6 {
        h.step();
    }
    let theme = h.state().prefs.theme.name();
    for (pair, at) in low(h) {
        all.entry(format!("{theme}: {pair}"))
            .or_insert_with(|| format!("{what}: {at}"));
    }
}

fn told(all: &BTreeMap<String, String>) -> String {
    all.iter().map(|(k, v)| format!("{k}  [{v}]\n")).collect()
}

#[test]
fn the_dialogs_meet_their_contrast_in_every_theme() {
    let loaded = shop_snapshot();
    let mut all = BTreeMap::new();
    for theme in THEMES {
        let mut h = shop("en-US", &loaded, (1440.0, 860.0));
        h.state_mut().prefs.theme = theme;
        for d in dialogs() {
            (d.open)(h.state_mut());
            look(&mut h, d.name, &mut all);
            reset(&mut h, &loaded);
        }
    }
    assert!(all.is_empty(), "{} pairs:\n{}", all.len(), told(&all));
}

#[test]
fn the_views_and_the_panes_meet_their_contrast_in_every_theme() {
    let loaded = shop_snapshot();
    let mut all = BTreeMap::new();
    for theme in THEMES {
        let mut h = shop("en-US", &loaded, (1800.0, 1000.0));
        h.state_mut().prefs.theme = theme;
        look(&mut h, "Report view", &mut all);
        select_chart(h.state_mut());
        let p = &mut h.state_mut().prefs.panes;
        (p.selection, p.bookmarks, p.sync) = (true, true, true);
        for tab in [
            crate::format_pane::Tab::Build,
            crate::format_pane::Tab::Format,
            crate::format_pane::Tab::Analytics,
        ] {
            h.state_mut().panes.format.tab = tab;
            look(&mut h, &format!("{tab:?} tab"), &mut all);
        }
        for tab in [Tab::Data, Tab::Model, Tab::Query, Tab::Tmdl] {
            h.state_mut().show_tab(tab);
            look(&mut h, &format!("{tab:?} view"), &mut all);
        }
        h.state_mut().show_tab(Tab::Report);
        for tab in crate::ribbon::TABS {
            h.state_mut().ribbon_tab = tab;
            look(&mut h, &format!("{tab:?} ribbon"), &mut all);
        }
        crate::palette::toggle(h.state_mut());
        look(&mut h, "Command palette", &mut all);
        h.state_mut().palette = None;
        h.state_mut().backstage = Some(crate::backstage::Backstage::new(crate::backstage::Page::Home));
        look(&mut h, "File view", &mut all);
    }
    assert!(all.is_empty(), "{} pairs:\n{}", all.len(), told(&all));
}

/// The small filled triangles of the last frame (a sort mark, and others): where, and the contrast.
fn triangles(h: &Harness<'_, App>) -> Vec<(Pos2, f32)> {
    let shapes = flat(h);
    shapes
        .iter()
        .enumerate()
        .filter_map(|(i, (clip, s))| match s {
            Shape::Path(p) if p.closed && p.points.len() == 3 && p.fill.a() == 255 => {
                let c = p.visual_bounding_rect().center();
                let bg = under(&shapes, i, c).filter(|_| clip.contains(c))?;
                Some((c, contrast(p.fill, bg)))
            }
            _ => None,
        })
        .collect()
}

/// G373: the numbers, the yes/no values and the sort mark of a command's answer were in the ink of
/// an accent fill, about 1:1 on the dark card.
#[test]
fn an_answer_meets_its_contrast_in_every_theme() {
    let loaded = shop_snapshot();
    let mut all = BTreeMap::new();
    let table = json!({"tables": [{"name": "Sales", "rows": 12, "size": 3.5}, {"name": "Dates", "rows": 7, "size": 1.5}]});
    let values = json!({"count": 5, "saved": true, "size": {"rows": 12, "partial": false}});
    for theme in THEMES {
        let mut h = shop("en-US", &loaded, (1440.0, 860.0));
        h.state_mut().prefs.theme = theme;
        for (what, answer) in [("a table", &table), ("values", &values), ("a number", &json!(42))] {
            h.state_mut().cmd.view = None;
            h.state_mut().cmd.result = Some(("model.summary", Some(Ok(answer.clone()))));
            look(&mut h, what, &mut all);
            if what == "a table" {
                let before = triangles(&h);
                h.state_mut().cmd.view.as_mut().unwrap().grids[0].click(1);
                look(&mut h, "a sorted table", &mut all);
                let marks = triangles(&h);
                let (_, c) = marks
                    .iter()
                    .find(|(at, _)| before.iter().all(|(b, _)| b != at))
                    .expect("the sort mark");
                assert!(*c >= 3.0, "{theme:?}: the sort mark is {c:.2}:1");
            }
        }
    }
    assert!(all.is_empty(), "{} pairs:\n{}", all.len(), told(&all));
}

/// The "Update model" lenses of a DAX query, on cards of their own, had the same ink (G373).
#[test]
fn the_lenses_of_a_query_meet_their_contrast_in_every_theme() {
    let mut h = view("en-US");
    type_query(
        &mut h,
        "DEFINE\n    MEASURE Sales[Count] = COUNTROWS(Sales)\nEVALUATE ROW(\"C\", [Count])",
    );
    let mut all = BTreeMap::new();
    for theme in THEMES {
        h.state_mut().prefs.theme = theme;
        look(&mut h, "DAX query view", &mut all);
        h.get_by_label("Update model: Add new measure Count");
    }
    assert!(all.is_empty(), "{} pairs:\n{}", all.len(), told(&all));
}

/// G502: the bands that say under which roles the report is shown were see-through over nothing in
/// a report shown alone: dark words on dark brown in the light theme.
#[test]
fn the_bands_over_a_report_alone_meet_their_contrast_in_every_theme() {
    let shop_report = shop_snapshot();
    let mut all = BTreeMap::new();
    for (part, value, words) in [
        (
            "view",
            json!({"role": "reader", "model_roles": ["East"]}),
            "Model roles applied",
        ),
        (
            "interaction",
            json!({"view_as": {"roles": ["East"]}}),
            "Now viewing as",
        ),
        // (what an editor meets over the report: the same bands)
        ("settings", json!({"paused": true}), "Visual queries are paused"),
        ("shifted_groups", json!(1), "Some groups of visuals"),
    ] {
        let mut loaded = shop_report.clone();
        let mut snap = (*loaded.snap).clone();
        let of_report = matches!(part, "settings" | "shifted_groups");
        if of_report {
            snap["report"][part] = value;
        } else {
            snap[part] = value;
        }
        loaded.snap = std::sync::Arc::new(snap);
        for theme in THEMES {
            let mut h = shop("en-US", &loaded, (1100.0, 700.0));
            h.state_mut().prefs.theme = theme;
            if !of_report {
                h.state_mut().chrome = crate::reading::Chrome::Report {
                    tabs: true,
                    fixed: true,
                };
            }
            look(&mut h, words, &mut all);
            assert!(h.query_all_by_label_contains(words).count() > 0, "{words}");
        }
    }
    assert!(all.is_empty(), "{} pairs:\n{}", all.len(), told(&all));
}
