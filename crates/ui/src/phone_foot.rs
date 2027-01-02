//! The bar at the foot of a phone held upright (docs/dev/browser-app.md, "On a phone"): the reports of the server
//! ([`crate::phone_home`]), the pages, the filters with how
//! many are in use, and Share, each an icon of the app over its name. Each opens its sheet
//! ([`crate::phone_sheet`]); what has nothing to open is not there, and without any of them nor is the bar.
//!
//! Role: navigate report page (ui)

use egui::{Align2, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

use crate::App;
use crate::icons::{self, Icon};
use crate::keyboard::Section;
use crate::phone::Frame;
use crate::phone_sheet::{self, What};
use crate::reading::Chrome;
use crate::theme::{self, Tokens};
use crate::widgets;

/// Height of the bar.
pub const FOOT_H: f32 = 58.0;

/// Whether the window has the bar in place of the page tabs, or would when it has something to hold.
pub fn holds(app: &App, ctx: &egui::Context) -> bool {
    app.chrome == Chrome::Viewer
        && app.tab == crate::app::Tab::Report
        && app.report_loaded()
        && crate::phone::frame(app, ctx) == Some(Frame::Upright)
}

/// Whether there are filters to open: a choice on the page, or those of the visual selected on it.
pub fn filters(app: &App) -> bool {
    !app.phone.filters.choices.is_empty() || (app.cmd.visual.is_some() && crate::panes::filters_offered(app))
}

/// What a button of the bar opens.
#[derive(Clone, Copy)]
enum Opens {
    Home,
    Sheet(What),
}

/// What the bar holds now.
fn items(app: &App, ctx: &egui::Context) -> Vec<(Opens, Icon, &'static str)> {
    let l = app.lang;
    let mut out = Vec::new();
    if crate::phone_home::offered(app, ctx) {
        out.push((Opens::Home, Icon::Home, l.t("Reports", "Rapports")));
    }
    let snap = app.loaded.as_ref().map(|l| &l.snap);
    let pages = snap.map_or(0, |s| {
        let all = crate::page_tabs::tab_pages(s);
        all.iter().filter(|p| !p.hidden).count()
    });
    if pages > 1 {
        out.push((Opens::Sheet(What::Pages), Icon::Page, l.t("Pages", "Pages")));
    }
    if filters(app) {
        out.push((
            Opens::Sheet(What::Filters),
            Icon::Filter,
            l.t("Filters", "Filtres"),
        ));
    }
    if !crate::reading::shared(app).is_empty() {
        out.push((Opens::Sheet(What::Share), Icon::Export, l.t("Share", "Partager")));
    }
    out
}

/// The bar.
pub fn show(app: &mut App, ui: &mut Ui) {
    let all = items(app, ui.ctx());
    if all.is_empty() {
        return;
    }
    let t = Tokens::of(app.prefs.theme);
    let r = egui::Panel::bottom("bicraft-phone-foot")
        .exact_size(FOOT_H)
        .frame(egui::Frame::NONE.fill(t.chrome))
        .show(ui, |ui| {
            let room = ui.max_rect();
            let w = room.width() / all.len() as f32;
            for (i, (what, icon, label)) in all.into_iter().enumerate() {
                let at = Rect::from_min_size(
                    pos2(room.min.x + i as f32 * w, room.min.y),
                    vec2(w, room.height()),
                );
                if item(app, ui, at, what, icon, label) {
                    match what {
                        Opens::Home => crate::phone_home::open(app, ui.ctx()),
                        Opens::Sheet(what) => phone_sheet::toggle(app, what),
                    }
                }
            }
        });
    crate::keyboard::section(app, ui, Section::PageTabs, r.response.rect);
}

fn item(app: &App, ui: &Ui, at: Rect, what: Opens, icon: Icon, label: &str) -> bool {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let on = matches!(what, Opens::Sheet(w) if phone_sheet::shown(app) == Some(w));
    let used = match what {
        Opens::Sheet(What::Filters) => crate::phone_filters::in_use(app),
        _ => 0,
    };
    let r = ui.interact(at, ui.scope_id().with(label), Sense::click());
    let said = if used > 0 {
        crate::trn!(
            l,
            used,
            ["{name}, {n} in use", "{name}, {n} in use"],
            ["{name}, {n} utilisé", "{name}, {n} utilisés"],
            name = label
        )
    } else {
        label.to_string()
    };
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &said));
    widgets::switches(&r, on);
    let p = ui.painter();
    let cell = at.shrink2(vec2(6.0, 4.0));
    let round = CornerRadius::same(10);
    let fill = if on {
        t.selected
    } else if r.is_pointer_button_down_on() {
        t.pressed
    } else if r.hovered() {
        t.hover
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(cell, round, fill);
    if r.has_focus() {
        p.rect_stroke(cell, round, Stroke::new(2.0, t.focus), StrokeKind::Inside);
    }
    let c = pos2(at.center().x, at.min.y + 21.0);
    icons::paint(
        p,
        Rect::from_center_size(c, vec2(24.0, 24.0)),
        icon,
        t.text,
        false,
    );
    let name = if on { theme::bold(12.0) } else { theme::font(12.0) };
    p.text(
        pos2(at.center().x, at.max.y - 14.0),
        Align2::CENTER_CENTER,
        label,
        name,
        t.text,
    );
    if used > 0 {
        let c = pos2(c.x + 15.0, c.y - 7.0);
        p.circle_filled(c, 9.0, t.accent);
        p.text(
            c,
            Align2::CENTER_CENTER,
            used.min(99).to_string(),
            theme::bold(11.0),
            t.accent_text,
        );
    }
    r.clicked()
}
