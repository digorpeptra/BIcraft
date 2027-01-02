//! A data point's default tooltip, drawn as Power BI Desktop 2.160.1233.0 draws it
//! (docs/formats/tooltips.md): a square box in the report theme's `visualTooltip` background,
//! labels right-aligned in its `titleFontColor`, values in its `valueFontColor`, at its
//! `fontSize`; a line chart's category as a bold head and a dot in each line's colour before its
//! row. Without a theme style, Desktop's own: white, #333333, 9 pt. The colours are the report's
//! (like the page), not the app's chrome: white on black when the page is drawn in high contrast.
//!
//! Role: render visual value (ui, desktop-compatible)

use bicraft_render::PageImage;
use bicraft_render::hover::{Hover, Plot, Stop};
use egui::{Align, Color32, Context, Id, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, pos2, vec2};
use serde_json::Value;

use crate::App;
use crate::app::clip;
use crate::theme;

/// Desktop's tooltip without a theme style (white box, #333333 text, 9 pt).
const DEFAULT_BG: Color32 = Color32::WHITE;
const DEFAULT_TEXT: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
const DEFAULT_PT: f32 = 9.0;
/// The box's padding and the series dot's diameter, in points (Desktop: 16 and 10 CSS px).
const PADDING: i8 = 16;
const DOT: f32 = 10.0;
/// Radius of the dot at each line's value, in report pixels.
const GUIDE_DOT: f32 = 4.5;
/// Between two columns of the box.
const GAP: f32 = 12.0;
/// Most rows shown.
const MAX_ROWS: usize = bicraft_render::hover::MAX_ROWS;

/// The look of a report's tooltips.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub background: Color32,
    pub label: Color32,
    pub value: Color32,
    /// The box's edge, which high contrast needs on a page as dark as it.
    pub edge: Option<Color32>,
    /// Text size in points (egui points are CSS pixels: 4/3 of the font size in pt).
    pub size: f32,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            background: DEFAULT_BG,
            label: DEFAULT_TEXT,
            value: DEFAULT_TEXT,
            edge: None,
            size: DEFAULT_PT * 4.0 / 3.0,
        }
    }
}

fn hex(v: Option<&Value>) -> Option<Color32> {
    let s = v?.as_str()?.trim().strip_prefix('#')?;
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let byte = |i: usize| s.get(i..i + 2).and_then(|b| u8::from_str_radix(b, 16).ok());
    Some(Color32::from_rgb(byte(0)?, byte(2)?, byte(4)?))
}

/// The tooltip look of the report `app` shows: its theme's, or white on black in high contrast, like its page.
pub fn look_of(app: &App) -> Look {
    let look = app.loaded.as_ref().map(|l| look(&l.snap)).unwrap_or_default();
    if !app.prefs.report_contrast {
        return look;
    }
    Look {
        background: Color32::BLACK,
        label: Color32::WHITE,
        value: Color32::WHITE,
        edge: Some(Color32::WHITE),
        ..look
    }
}

/// The tooltip look of the report in `snap` (the theme's `*` `visualTooltip` style).
pub fn look(snap: &Value) -> Look {
    let style = snap.pointer("/report/theme/styles/*/visualTooltip");
    let get = |k: &str| style.and_then(|s| s.get(k));
    let d = Look::default();
    Look {
        background: hex(get("background")).unwrap_or(d.background),
        label: hex(get("titleFontColor")).unwrap_or(d.label),
        value: hex(get("valueFontColor")).unwrap_or(d.value),
        edge: None,
        size: get("fontSize")
            .and_then(Value::as_f64)
            .filter(|x| x.is_finite())
            .map_or(d.size, |pt| (pt as f32).clamp(6.0, 30.0) * 4.0 / 3.0),
    }
}

/// One data point's tooltip: an optional head, (label, value) rows and each row's series colour.
#[derive(Debug, Clone, Copy)]
pub struct Tip<'a> {
    pub head: Option<&'a str>,
    pub rows: &'a [(String, String)],
    pub marks: &'a [Option<[u8; 3]>],
    /// Of a visual that reads from right to left: the dots and labels at the right of the values.
    pub rtl: bool,
}

/// Shows `tip` over everything with its top-left corner at `at` (screen points).
pub fn show_at(ctx: &Context, id: Id, at: Pos2, look: &Look, tip: Tip<'_>) {
    egui::Area::new(id)
        .fixed_pos(at)
        .order(egui::Order::Tooltip)
        .interactable(false)
        .show(ctx, |ui| show(ui, look, tip));
}

/// What the pointer at `at` (report pixels) reads of the page (`bicraft_render::hover`); nothing
/// on the data table of Show as a table (crate::focus).
pub fn read(img: &PageImage, at: Pos2) -> Option<Hover<'_>> {
    img.hover(at.x, at.y)
        .filter(|h| h.visual != crate::focus::TABLE_VISUAL)
}

/// Shows the tooltip of what the pointer at `p` (a screen point) reads.
pub fn show_hover(app: &App, ui: &Ui, h: &Hover<'_>, p: Pos2) {
    let (head, rows, marks) = h.tip();
    if rows.is_empty() {
        return;
    }
    let look = look_of(app);
    let tip = Tip {
        head,
        rows,
        marks,
        rtl: app.reads_rtl(h.visual),
    };
    show_at(
        ui.ctx(),
        Id::unique("bicraft-tip"),
        p + vec2(16.0, 16.0),
        &look,
        tip,
    );
}

/// Draws a line chart's category being read over the page at `rect` (`zoom` screen points per
/// report pixel): a thin line down the plot and a dot at each line's value. The colours are the
/// drawing's own (`bicraft_render::hover::Plot::guide`), so they stand out on the report's
/// background and in high contrast.
pub fn guide(ui: &Ui, rect: Rect, zoom: f32, stop: Option<(&Plot, &Stop)>) {
    let Some((plot, stop)) = stop else { return };
    let color = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
    let at = |x: f32, y: f32| pos2(rect.min.x + x * zoom, rect.min.y + y * zoom);
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let (x, y, w, h) = plot.area;
    if stop.x >= x && stop.x <= x + w {
        painter.line_segment(
            [at(stop.x, y), at(stop.x, y + h)],
            Stroke::new(1.0, color(plot.guide)),
        );
    }
    for (y, c) in &stop.dots {
        painter.circle_filled(at(stop.x, *y), GUIDE_DOT * zoom, color(*c));
    }
}

/// Draws a tooltip's rows: the head (bold, in the value colour), then each (label, value) row
/// with its series dot when `marks` gives one.
pub fn show(ui: &mut Ui, look: &Look, tip: Tip<'_>) {
    let Tip {
        head,
        rows,
        marks,
        rtl,
    } = tip;
    let rows: Vec<(String, String)> = rows
        .iter()
        .take(MAX_ROWS)
        .map(|(k, v)| (clip(k, 80), clip(v, 120)))
        .collect();
    let font = theme::font(look.size);
    // the labels' column is as wide as its widest label, each label against its right edge (from
    // right to left it is the values', at the left, that are)
    let widest = |ui: &mut Ui, text: fn(&(String, String)) -> &String| {
        rows.iter()
            .map(|r| {
                ui.fonts_mut(|f| {
                    f.layout_no_wrap(text(r).clone(), font.clone(), look.label)
                        .size()
                        .x
                })
            })
            .fold(0.0_f32, f32::max)
    };
    let label_w = widest(ui, |r| &r.0);
    let value_w = if rtl { widest(ui, |r| &r.1) } else { 0.0 };
    let to_the_right = |ui: &mut Ui, w: f32, text: RichText| {
        ui.allocate_ui_with_layout(vec2(w, look.size), Layout::right_to_left(Align::Center), |ui| {
            ui.set_min_width(w);
            ui.label(text);
        });
    };
    egui::Frame::NONE
        .fill(look.background)
        .stroke(look.edge.map_or(Stroke::NONE, |c| Stroke::new(1.0, c)))
        .inner_margin(egui::Margin::same(PADDING))
        .shadow(ui.style().visuals.popup_shadow)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 4.0);
            let dots = marks.iter().any(Option::is_some);
            if let Some(h) = head {
                let h = RichText::new(clip(h, 120))
                    .font(theme::bold(look.size))
                    .color(look.value);
                if rtl {
                    let dot_w = if dots { DOT + GAP } else { 0.0 };
                    to_the_right(ui, value_w + GAP + label_w + dot_w, h);
                } else {
                    ui.label(h);
                }
            }
            egui::Grid::new("bicraft-data-tip")
                .num_columns(if dots { 3 } else { 2 })
                .spacing(vec2(GAP, 4.0))
                .show(ui, |ui| {
                    let dot = |ui: &mut Ui, i: usize| {
                        let (r, p) = ui.allocate_painter(vec2(DOT, look.size), Sense::hover());
                        if let Some([red, green, blue]) = marks.get(i).copied().flatten() {
                            p.circle_filled(r.rect.center(), DOT / 2.0, Color32::from_rgb(red, green, blue));
                        }
                    };
                    for (i, (k, v)) in rows.iter().enumerate() {
                        let label = RichText::new(k).font(font.clone()).color(look.label);
                        let value = RichText::new(v).font(font.clone()).color(look.value);
                        if rtl {
                            to_the_right(ui, value_w, value);
                            ui.label(label);
                            if dots {
                                dot(ui, i);
                            }
                        } else {
                            if dots {
                                dot(ui, i);
                            }
                            to_the_right(ui, label_w, label);
                            ui.label(value);
                        }
                        ui.end_row();
                    }
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_theme_sets_the_look_and_desktop_s_is_the_default() {
        let snap = json!({"report": {"theme": {"styles": {"*": {"visualTooltip": {
            "background": "#0F2235", "titleFontColor": "#475667", "valueFontColor": "#FFFFFF", "fontSize": 12}}}}}});
        let l = look(&snap);
        assert_eq!(l.background, Color32::from_rgb(0x0F, 0x22, 0x35));
        assert_eq!(l.label, Color32::from_rgb(0x47, 0x56, 0x67));
        assert_eq!(l.value, Color32::WHITE);
        assert!(l.size > Look::default().size);
        assert_eq!(look(&json!({})), Look::default());
        // hostile values fall back
        let bad = json!({"report": {"theme": {"styles": {"*": {"visualTooltip": {
            "background": "#12", "titleFontColor": 5, "valueFontColor": "#ÉÉÉÉÉÉ", "fontSize": 1e300}}}}}});
        let l = look(&bad);
        assert_eq!(
            (l.background, l.label, l.value),
            (DEFAULT_BG, DEFAULT_TEXT, DEFAULT_TEXT)
        );
        assert!(l.size.is_finite() && l.size <= 40.0);
    }
}
