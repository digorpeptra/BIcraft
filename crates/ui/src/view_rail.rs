//! The view rail (docs/dev/interface.md "Documents and tabs", docs/dev/interface.md, "The window's layout"): a
//! narrow strip at the window's
//! left edge, under the ribbon, with one icon button per view (Report, Data, Model, DAX query,
//! TMDL, Validation). The view shown has the `selected` fill and an accent bar on its left edge;
//! each button has its tooltip and an accessible name with its selected state, takes the focus
//! (Ctrl+F6 reaches the rail, [`crate::keyboard::Section::Views`]) and Enter or Space shows its
//! view. Pure view state: switching views runs no command.

use egui::{CornerRadius, Rect, Sense, Ui, pos2, vec2};

use crate::App;
use crate::app::Tab;
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::keyboard::{self, Section};
use crate::theme::Tokens;

/// The rail's width.
pub const RAIL_W: f32 = 44.0;
/// A button's height.
const BUTTON_H: f32 = 40.0;
/// The icon's side.
const ICON: f32 = 20.0;
/// The selected view's bar: width and height.
const BAR: (f32, f32) = (3.0, 20.0);

/// The views, top to bottom, with their icons.
pub const VIEWS: [(Tab, Icon); 5] = [
    (Tab::Report, Icon::Chart),
    (Tab::Data, Icon::Table),
    (Tab::Model, Icon::Model),
    (Tab::Query, Icon::Measure),
    (Tab::Tmdl, Icon::File),
];

/// The name of `view`'s button: its tooltip and accessible name.
pub fn name(view: Tab, l: Lang) -> &'static str {
    match view {
        // (the Validation view is the Problems pane now, and is never shown)
        Tab::Report | Tab::Validation => l.t("Report view", "Vue rapport"),
        Tab::Data => l.t("Data view", "Vue données"),
        Tab::Model => l.t("Model view", "Vue modèle"),
        Tab::Query => l.t("DAX query view", "Vue de requête DAX"),
        Tab::Tmdl => l.t("TMDL view", "Vue TMDL"),
    }
}

/// Draws the rail as a left panel of `ui` (call it after the top and bottom panels that span the
/// window, before the formula bar and the view).
pub fn show(app: &mut App, ui: &mut Ui) {
    let t = Tokens::of(app.prefs.theme);
    let r = egui::Panel::left("bicraft-view-rail")
        .exact_size(RAIL_W)
        .resizable(false)
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(0, 6)),
        )
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
            let l = app.lang;
            for (view, icon) in VIEWS {
                if button(ui, &t, icon, name(view, l), app.tab == view).clicked() && app.tab != view {
                    app.backstage = None;
                    app.show_tab(view);
                }
            }
        });
    keyboard::section(app, ui, Section::Views, r.response.rect);
}

/// One view's button: the icon, the `selected` fill and the accent bar when `on`, the `hover`
/// fill when hovered.
fn button(ui: &mut Ui, t: &Tokens, icon: Icon, name: &str, on: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(RAIL_W, BUTTON_H), Sense::click());
    let p = ui.painter_at(rect);
    let fill = rect.shrink2(vec2(5.0, 2.0));
    if on {
        p.rect_filled(fill, CornerRadius::same(4), t.selected);
        let bar = Rect::from_min_size(
            pos2(rect.min.x + 1.0, rect.center().y - BAR.1 / 2.0),
            vec2(BAR.0, BAR.1),
        );
        p.rect_filled(bar, CornerRadius::same(1), t.accent);
    } else if resp.hovered() {
        p.rect_filled(fill, CornerRadius::same(4), t.hover);
    }
    icons::paint(
        &p,
        Rect::from_center_size(rect.center(), vec2(ICON, ICON)),
        icon,
        t.text,
        false,
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    resp.on_hover_text(name)
}
