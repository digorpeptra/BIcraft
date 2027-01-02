//! Insert › Icons (G147): the gallery of the Lucide icon set (`bicraft_lucide`). A search box
//! (English or French words, accents optional) filters the icons, drawn in the colour chosen; the
//! colour is a theme swatch (the foreground or a data colour, as `icon.add`'s `theme_color`) or a
//! hex colour; the size and stroke width are typed. Insert runs `icon.add` on the page shown, the
//! new icon is selected, and the status bar (the polite live region) says how many icons match
//! and what was inserted; an error stays in the window. The palette's Find icons
//! (`icon.search`) opens the same window with its query. Change icon, in an inserted icon's menu,
//! opens it on that icon; Apply then runs `icon.set`.
//!
//! Role: create png (ui)

use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, Ui, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::ribbon::VisualSel;
use crate::theme::Tokens;
use crate::widgets::{self, Why};

pub const COMMAND: &str = "icon.add";
/// Change icon: the gallery on the selected icon.
pub const SET: &str = "icon.set";
/// The palette's entry that opens the gallery with its query.
pub const SEARCH: &str = "icon.search";
/// Most icons the gallery draws at once (the search narrows the rest).
pub const MAX_SHOWN: usize = 160;
/// A tile's side and its thumbnail's, in points.
const TILE: f32 = 44.0;
const THUMB: f32 = 28.0;
/// The theme swatches offered: the foreground and the first data colours.
const DATA_SWATCHES: usize = 8;

/// The colour the icon takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// A theme swatch (`theme_color`: 1 the foreground, 2… the data colours).
    Theme(i64),
    /// The hex colour typed.
    Hex,
}

/// The open gallery.
#[derive(Debug, Clone, PartialEq)]
pub struct Gallery {
    /// The inserted icon being changed; `None`: a new one is inserted.
    pub editing: Option<VisualSel>,
    pub query: String,
    /// The icon picked (its Lucide name).
    pub picked: Option<String>,
    pub paint: Paint,
    pub hex: String,
    pub size: f64,
    pub stroke: f64,
    /// The command's error, or why Insert is refused.
    pub problem: Option<String>,
    /// The query whose match count the status bar last said.
    said: Option<String>,
    /// Focus the search box on the next frame.
    focus: bool,
}

impl Default for Gallery {
    fn default() -> Self {
        Gallery {
            editing: None,
            query: String::new(),
            picked: None,
            paint: Paint::Theme(1),
            hex: "#118DFF".into(),
            size: 64.0,
            stroke: 2.0,
            problem: None,
            said: None,
            focus: true,
        }
    }
}

/// Opens the gallery, with `query` typed.
pub fn open(app: &mut App, query: &str) {
    app.cmd.icons = Some(Gallery {
        query: query.chars().take(200).collect(),
        ..Gallery::default()
    });
}

/// The icon the image visual `sel` shows (the snapshot's `image.icon`), `None` for another image.
pub fn icon_on<'a>(app: &'a App, sel: &VisualSel) -> Option<&'a Value> {
    crate::rich::snap_visual(app, &sel.page, &sel.visual)?.pointer("/image/icon")
}

/// Opens the gallery on the selected icon, or says to select one.
fn open_selected(app: &mut App) {
    let found = app
        .cmd
        .visual
        .clone()
        .and_then(|sel| Some((icon_on(app, &sel)?.clone(), sel)));
    let Some((icon, sel)) = found else {
        app.status = app
            .lang
            .t("Select an icon first.", "Sélectionnez d'abord une icône.")
            .into();
        return;
    };
    let text = |k: &str| {
        icon.get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    open(app, &text("name"));
    if let Some(g) = app.cmd.icons.as_mut() {
        g.editing = Some(sel);
        g.picked = Some(text("name"));
        g.hex = text("color");
        g.paint = icon
            .get("theme_color")
            .and_then(Value::as_i64)
            .map_or(Paint::Hex, Paint::Theme);
        if let Some(w) = icon.get("stroke_width").and_then(Value::as_f64) {
            g.stroke = w;
        }
    }
}

/// The ribbon button (or the palette) runs `icon.add` without an icon, or `icon.search`: the
/// gallery opens instead.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    match id {
        COMMAND if params.get("icon").is_none() => {
            open(app, "");
            true
        }
        SET if params.get("icon").is_none()
            && params.get("color").is_none()
            && params.get("theme_color").is_none()
            && params.get("stroke_width").is_none() =>
        {
            open_selected(app);
            true
        }
        SEARCH => {
            let q = params
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            open(app, &q);
            true
        }
        _ => false,
    }
}

/// `#RRGGBB` (or `#RGB`) as a colour.
pub(crate) fn hex_color(s: &str) -> Option<Color32> {
    let h = s.trim().strip_prefix('#')?;
    let full: String = match h.len() {
        3 => h.chars().flat_map(|c| [c, c]).collect(),
        6 => h.to_string(),
        _ => return None,
    };
    let n = u32::from_str_radix(&full, 16).ok()?;
    Some(Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

/// The theme swatches as `(theme_color, hex)`: the foreground, then the data colours.
pub(crate) fn swatches(app: &App) -> Vec<(i64, String)> {
    let Some(l) = app.loaded.as_ref() else {
        return Vec::new();
    };
    // a report without a theme: Desktop's foreground swatch is black (theme.rs, `color`)
    let fg = l
        .snap
        .pointer("/report/theme/foreground")
        .and_then(Value::as_str)
        .unwrap_or("#000000")
        .to_string();
    let mut out = vec![(1, fg)];
    for (i, c) in bicraft_render::data_colors(&l.snap)
        .into_iter()
        .take(DATA_SWATCHES)
        .enumerate()
    {
        out.push((i as i64 + 2, c));
    }
    out
}

/// The hex colour the icons are drawn in, if the choice gives one.
fn chosen_hex(g: &Gallery, sw: &[(i64, String)]) -> Option<String> {
    match g.paint {
        Paint::Hex => hex_color(&g.hex).map(|_| g.hex.trim().to_uppercase()),
        Paint::Theme(id) => sw.iter().find(|s| s.0 == id).map(|s| s.1.to_uppercase()),
    }
}

/// The command and its params, or why Insert is refused.
pub fn call(app: &App, g: &Gallery) -> Result<Call, String> {
    let l = app.lang;
    let icon = g.picked.as_deref().ok_or_else(|| {
        l.t("Pick an icon first.", "Choisissez d'abord une icône.")
            .to_string()
    })?;
    let (id, mut p) = match &g.editing {
        Some(sel) => (
            SET,
            json!({"page": sel.page, "visual": sel.visual, "icon": icon, "stroke_width": g.stroke}),
        ),
        None => (
            COMMAND,
            json!({"page": page_shown(app)?, "icon": icon, "size": g.size, "stroke_width": g.stroke}),
        ),
    };
    match g.paint {
        Paint::Theme(id) => p["theme_color"] = json!(id),
        Paint::Hex => {
            if hex_color(&g.hex).is_none() {
                return Err(l
                    .t(
                        "Type a colour like #118DFF.",
                        "Saisissez une couleur comme #118DFF.",
                    )
                    .into());
            }
            p["color"] = json!(g.hex.trim());
        }
    }
    Ok(Call { id, params: p })
}

/// The page an icon is inserted on.
fn page_shown(app: &App) -> Result<String, String> {
    let l = app.lang;
    app.page_names()
        .get(app.active_page())
        .map(|p| p.0.clone())
        .ok_or_else(|| {
            l.t("Open a report page first.", "Ouvrez d'abord une page de rapport.")
                .to_string()
        })
}

/// `icon.add`'s answer: the icon is selected, the status bar says it and the gallery closes; an
/// error stays in the gallery and is said too.
pub fn answer(app: &mut App, r: Result<Value, String>) {
    let l = app.lang;
    match r {
        Ok(v) if app.cmd.icons.as_ref().is_some_and(|g| g.editing.is_some()) => {
            app.status = crate::tr!(
                l,
                "Icon changed: {icon}",
                "Icône modifiée : {icon}",
                icon = v.get("icon").and_then(Value::as_str).unwrap_or_default()
            );
            app.cmd.icons = None;
        }
        Ok(v) => {
            app.status = crate::tr!(
                l,
                "Icon inserted: {icon}",
                "Icône insérée : {icon}",
                icon = v.get("icon").and_then(Value::as_str).unwrap_or_default()
            );
            crate::rich::answer(app, crate::rich::Step::Inserted { edit: false }, Ok(v));
            app.cmd.icons = None;
        }
        Err(e) => {
            let e = crate::app::clip(&e, 600);
            app.status = if app.cmd.icons.as_ref().is_some_and(|g| g.editing.is_some()) {
                crate::tr!(
                    l,
                    "Icon not changed: {error}",
                    "Icône non modifiée : {error}",
                    error = e
                )
            } else {
                crate::tr!(
                    l,
                    "Icon not inserted: {error}",
                    "Icône non insérée : {error}",
                    error = e
                )
            };
            match app.cmd.icons.as_mut() {
                Some(g) => g.problem = Some(e),
                None => app.error = Some(e),
            }
        }
    }
}

/// Draws the open gallery.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut g) = app.cmd.icons.take() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    egui::Window::new(l.t("Icons", "Icônes"))
        .id(egui::Id::unique("bicraft-icon-gallery"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 460.0);
            widgets::dialog_body(ui, "bicraft-icon-gallery-body", |ui| body(app, ui, &mut g, l));
            footer(app, ui, &mut g, l, &mut close);
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    app.cmd.icons = (open && !close).then_some(g);
}

/// An icon's thumbnail texture in colour `hex`, `px` pixels square (cached per frame data).
pub(crate) fn thumbnail(
    ctx: &egui::Context,
    icon: &bicraft_lucide::Icon,
    hex: &str,
    px: u32,
) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique(("bicraft-lucide-thumb", icon.name.as_str(), hex, px));
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let svg = icon.styled(hex, 2.0, None)?;
    let rgba = bicraft_render::image_rgba(svg.as_bytes(), px)?;
    let img = egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &rgba);
    let t = ctx.load_texture(
        format!("lucide-{}-{hex}-{px}", icon.name),
        img,
        egui::TextureOptions::LINEAR,
    );
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    Some(t)
}

/// One icon's tile: its thumbnail, ringed when picked; its name is its accessible name.
pub(crate) fn tile(ui: &mut Ui, icon: &bicraft_lucide::Icon, hex: &str, on: bool) -> egui::Response {
    let px = (THUMB * ui.ctx().pixels_per_point()).round().clamp(8.0, 128.0) as u32;
    let tex = thumbnail(ui.ctx(), icon, hex, px);
    picture_tile(ui, tex.as_ref(), &icon.name, on)
}

/// A button that shows a small picture, `name` its words.
pub(crate) fn picture_tile(
    ui: &mut Ui,
    picture: Option<&egui::TextureHandle>,
    name: &str,
    on: bool,
) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(TILE, TILE), Sense::click());
    let p = ui.painter_at(rect.expand(2.0));
    if resp.hovered() || resp.has_focus() {
        p.rect_filled(rect, CornerRadius::same(4), t.hover);
    }
    if let Some(tex) = picture {
        let r = Rect::from_center_size(rect.center(), vec2(THUMB, THUMB));
        p.image(
            tex.id(),
            r,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    if on || resp.has_focus() {
        p.rect_stroke(
            rect.shrink(1.0),
            CornerRadius::same(4),
            Stroke::new(2.0, t.ring),
            egui::StrokeKind::Inside,
        );
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    resp.on_hover_text(name)
}

/// A theme swatch's button, labelled with its name and colour.
pub(crate) fn swatch(ui: &mut Ui, color: Color32, label: &str, on: bool) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect.shrink(2.0), CornerRadius::same(3), color);
    p.rect_stroke(
        rect.shrink(2.0),
        CornerRadius::same(3),
        Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    if on || resp.has_focus() {
        p.rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(2.0, t.ring),
            egui::StrokeKind::Inside,
        );
    }
    let name = label.to_string();
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &name));
    resp.on_hover_text(label)
}

/// Why the last Insert was refused, then Insert and Cancel.
fn footer(app: &mut App, ui: &mut Ui, g: &mut Gallery, l: Lang, close: &mut bool) {
    if let Some(p) = &g.problem {
        ui.add_space(4.0);
        ui.label(RichText::new(format!("⚠ {p}")).color(Tokens::of(app.prefs.theme).err_text));
    }
    let primary = widgets::Primary {
        label: if g.editing.is_some() {
            l.t("Apply", "Appliquer")
        } else {
            l.t("Insert", "Insérer")
        },
        enabled: g.picked.is_some(),
        why: l.t("Pick an icon first.", "Choisissez d'abord une icône."),
    };
    let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
    if footer.ok() {
        insert(app, g);
    }
    *close |= footer.cancel.clicked();
}

fn body(app: &mut App, ui: &mut Ui, g: &mut Gallery, l: Lang) {
    let t = Tokens::of(app.prefs.theme);
    // search
    let label = ui.label(l.t("Search icons", "Rechercher des icônes"));
    let r = ui
        .add(
            crate::text_box::TextEdit::singleline(&mut g.query)
                .char_limit(200)
                .hint_text(l.t(
                    "English or French words: arrow, flèche, chart…",
                    "Mots en anglais ou en français : flèche, arrow, graphique…",
                ))
                .desired_width(440.0),
        )
        .labelled_by(label.id);
    if g.focus {
        r.request_focus();
        g.focus = false;
    }
    if !crate::parts::ready(ui, l, bicraft_parts::ICONS) {
        return;
    }
    let hits = bicraft_lucide::search(&g.query);
    // the match count through the status bar, the live region, once per query
    if g.said.as_deref() != Some(g.query.as_str()) {
        app.status = crate::trn!(
            l,
            hits.len(),
            ["{n} icon found", "{n} icons found"],
            ["{n} icône trouvée", "{n} icônes trouvées"]
        );
        g.said = Some(g.query.clone());
    }
    let shown = hits.len().min(MAX_SHOWN);
    let note = if hits.len() > shown {
        crate::tr!(
            l,
            "Showing {shown} / {count}; type to narrow the list.",
            "Affichage de {shown} / {count} ; tapez pour affiner la liste.",
            shown,
            count = hits.len()
        )
    } else {
        crate::trn!(
            l,
            hits.len(),
            ["{n} icon found", "{n} icons found"],
            ["{n} icône trouvée", "{n} icônes trouvées"]
        )
    };
    ui.label(RichText::new(note).color(t.text_dim));
    let sw = swatches(app);
    let preview = chosen_hex(g, &sw).unwrap_or_else(|| {
        let c = t.text;
        format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
    });
    egui::ScrollArea::vertical()
        .id_salt("bicraft-icon-gallery-grid")
        .max_height(TILE * 5.0 + 8.0)
        .show(ui, |ui| {
            widgets::page_keys(ui);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                for icon in hits.iter().take(shown) {
                    let on = g.picked.as_deref() == Some(icon.name.as_str());
                    let r = tile(ui, icon, &preview, on);
                    if r.clicked() {
                        g.picked = Some(icon.name.clone());
                        g.problem = None;
                    }
                    if r.double_clicked() {
                        g.picked = Some(icon.name.clone());
                        insert(app, g);
                    }
                }
            });
        });
    if hits.is_empty() {
        ui.label(l.t(
            "No icon matches these words.",
            "Aucune icône ne correspond à ces mots.",
        ));
    }
    ui.add_space(4.0);
    let picked = g
        .picked
        .clone()
        .unwrap_or_else(|| l.t("none", "aucune").to_string());
    ui.label(crate::tr!(l, "Icon: {picked}", "Icône : {picked}", picked));
    // colour
    ui.add_space(4.0);
    ui.label(RichText::new(l.t("Colour", "Couleur")).font(crate::theme::bold(13.0)));
    ui.horizontal_wrapped(|ui| {
        for (id, hex) in &sw {
            let name = if *id == 1 {
                crate::tr!(
                    l,
                    "Theme text colour {hex}",
                    "Couleur du texte du thème {hex}",
                    hex
                )
            } else {
                crate::tr!(
                    l,
                    "Theme data colour {count} {hex}",
                    "Couleur de données du thème {count} {hex}",
                    count = id - 1,
                    hex
                )
            };
            let c = hex_color(hex).unwrap_or(t.text);
            if swatch(ui, c, &name, g.paint == Paint::Theme(*id)).clicked() {
                g.paint = Paint::Theme(*id);
            }
        }
    });
    ui.horizontal(|ui| {
        let mut custom = g.paint == Paint::Hex;
        let cr = ui.checkbox(&mut custom, l.t("Hex colour", "Couleur hexadécimale"));
        if cr.changed() {
            g.paint = if custom { Paint::Hex } else { Paint::Theme(1) };
        }
        ui.add_enabled(
            custom,
            crate::text_box::TextEdit::singleline(&mut g.hex)
                .char_limit(9)
                .desired_width(90.0),
        )
        .labelled_by(cr.id)
        .why(
            custom,
            l.t("Tick Hex colour first.", "Cochez d'abord Couleur hexadécimale."),
        );
    });
    // size and stroke
    ui.horizontal(|ui| {
        // an inserted icon has its size on the page
        if g.editing.is_none() {
            let lr = ui.label(l.t("Size (px)", "Taille (px)"));
            ui.add(egui::DragValue::new(&mut g.size).range(8.0..=1000.0).speed(1.0))
                .labelled_by(lr.id);
        }
        let lr = ui.label(l.t("Line width", "Épaisseur du trait"));
        ui.add(
            egui::DragValue::new(&mut g.stroke)
                .range(0.25..=6.0)
                .speed(0.05)
                .max_decimals(2)
                .custom_parser(crate::egui_names::typed(l)),
        )
        .labelled_by(lr.id);
    });
    ui.label(
        RichText::new(l.t(
            "Icons from Lucide (lucide.dev), ISC licence. A theme colour follows the report's theme.",
            "Icônes de Lucide (lucide.dev), licence ISC. Une couleur du thème suit le thème du rapport.",
        ))
        .color(t.text_dim),
    );
}

/// Runs `icon.add`, or `icon.set` on the icon being changed, with the gallery's values.
fn insert(app: &mut App, g: &mut Gallery) {
    match call(app, g) {
        Ok(c) => {
            g.problem = None;
            app.run(c, Then::Icon);
        }
        Err(e) => g.problem = Some(e),
    }
}
