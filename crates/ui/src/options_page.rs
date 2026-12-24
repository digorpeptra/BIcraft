//! File › Options and settings (the File view's page), as Power BI Desktop 2.160 shows it: two
//! entries, Options, which opens the Options dialog ([`crate::options_dialog`]), and Data source
//! settings, which opens that dialog ([`crate::source_settings`]). Either closes the File view, so
//! the dialog shows over the document; with no file, Options shows over the File view.

use egui::{Rect, RichText, Sense, Ui, vec2};

use crate::app::App;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};

/// An entry's height and its icon's size.
const ENTRY_H: f32 = 48.0;
const ICON: f32 = 24.0;

/// One entry: an icon and its name, a button for a screen reader.
fn entry(ui: &mut Ui, icon: Icon, label: &str, enabled: bool, t: &Tokens) -> egui::Response {
    let w = ui.available_width().min(520.0);
    let (rect, r) = ui.allocate_exact_size(
        vec2(w, ENTRY_H),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    if enabled && r.hovered() {
        ui.painter().rect_filled(rect, 4.0, t.hover);
    }
    let ink = if enabled { t.text } else { t.disabled };
    icons::paint(
        ui.painter(),
        Rect::from_center_size(egui::pos2(rect.left() + 24.0, rect.center().y), vec2(ICON, ICON)),
        icon,
        ink,
        !enabled,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 52.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        theme::font(16.0),
        ink,
    );
    r
}

/// The page: Options, then Data source settings.
pub fn show(app: &mut App, ui: &mut Ui) {
    let has_doc = app.has_doc();
    if has_doc && app.loaded.is_none() {
        ui.spinner();
        return;
    }
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    if entry(ui, Icon::Settings, l.t("Options", "Options"), true, &t).clicked() {
        // with no file the dialog shows over the File view, the only view there is
        app.close_backstage_now = has_doc;
        crate::options_dialog::open(app, crate::options_dialog::Page::start(has_doc));
    }
    let can = crate::ribbon::state(app, crate::source_settings::LIST);
    let label = l.t("Data source settings", "Paramètres de source de données");
    let r = entry(ui, Icon::Server, label, can.is_ok(), &t);
    if crate::panes::reason(r, l, &can).clicked() {
        app.close_backstage_now = true;
        crate::source_settings::open(app);
    }
    if let Err(why) = can {
        ui.label(
            RichText::new(crate::tr!(l, "Unavailable: {why}", "Indisponible : {why}", why))
                .font(theme::font(12.0))
                .color(t.text_dim),
        );
    }
}
