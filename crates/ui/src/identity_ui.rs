//! Design › Identity: the gallery of visual identities (docs/formats/visual-identity.md): the ready
//! ones, each drawn as a small chart in its own ground, fills and bar ends, the plain look, and
//! those the report keeps; a click runs `identity.apply`. Below it, what `identity.*` does besides:
//! save the selected visual's, import and export a file, delete one the report keeps.
//!
//! Role: render theme (ui)

use std::sync::OnceLock;

use egui::{Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::app::App;
use crate::i18n::Lang;
use crate::registry::Cmd;
use crate::theme::{self, Tokens};
use crate::widgets;

/// The gallery's button: the command whose button it is.
pub const COMMAND: &str = "identity.apply";
/// The look without a setting.
const PLAIN: &str = "Plain";

/// A ready identity as the gallery draws it.
struct Sample {
    name: String,
    settings: Value,
}

fn samples() -> &'static [Sample] {
    static S: OnceLock<Vec<Sample>> = OnceLock::new();
    S.get_or_init(|| {
        let mut out: Vec<Sample> = bicraft_visuals::IDENTITIES
            .iter()
            .filter_map(|t| {
                let v: Value = serde_json::from_str(t).ok()?;
                Some(Sample {
                    name: v.get("name")?.as_str()?.to_string(),
                    settings: v.get("settings")?.clone(),
                })
            })
            .collect();
        out.push(Sample {
            name: PLAIN.into(),
            settings: json!({}),
        });
        out
    })
}

/// The gallery name of the ready identity `name` (BIcraft's own names, translated).
fn label(name: &str, l: Lang) -> &str {
    match name {
        "Press" => l.t("Press", "Presse"),
        "Poster" => l.t("Poster", "Affiche"),
        "Soft" => l.t("Soft", "Douceur"),
        "Comic" => l.t("Comic", "Bande dessinée"),
        "Night" => l.t("Night", "Nuit"),
        "Plain" => l.t("Plain", "Sobre"),
        other => other,
    }
}

/// The identity the report is drawn in and those it keeps (the snapshot's `report.identity`).
fn of_report(app: &App) -> (Option<String>, Vec<String>) {
    let id = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.get("report")?.get("identity"));
    let kept = id
        .and_then(|i| i.get("kept"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|n| n.as_str().map(str::to_string))
        .collect();
    let now = id
        .and_then(|i| i.get("current"))
        .and_then(Value::as_str)
        .map(str::to_string);
    (now, kept)
}

const TILE: egui::Vec2 = vec2(108.0, 82.0);

/// Three bars in the settings' ground, colours, outline and shape: a sketch, not the drawing.
fn sketch(p: &egui::Painter, at: Rect, s: &Value, t: &Tokens) {
    let get = |section: &str, key: &str| s.get(section).and_then(|x| x.get(key));
    let color = |section: &str, key: &str| {
        get(section, key)
            .and_then(Value::as_str)
            .and_then(crate::themes_ui::hex)
    };
    let text = |section: &str, key: &str| get(section, key).and_then(Value::as_str).unwrap_or("");
    let ground = color("ground", "color").unwrap_or(Color32::WHITE);
    let page = color("ground", "page").unwrap_or(ground);
    p.rect_filled(at, CornerRadius::same(3), page);
    if page != ground {
        let card = at.shrink(3.0);
        let corner = CornerRadius::same(if get("ground", "corner").is_some() { 6 } else { 0 });
        if text("ground", "shadow") == "hard" {
            p.rect_filled(card.translate(vec2(1.5, 1.5)), corner, Color32::BLACK);
        }
        p.rect_filled(card, corner, ground);
    }
    p.rect_stroke(
        at,
        CornerRadius::same(3),
        Stroke::new(1.0, t.border),
        StrokeKind::Inside,
    );
    let ink = color("title", "color").unwrap_or(Color32::from_rgb(0x1f, 0x1e, 0x1c));
    let head = Rect::from_min_size(at.min + vec2(7.0, 6.0), vec2(40.0, 5.0));
    p.rect_filled(head, CornerRadius::ZERO, ink);
    // (the first colour of BIcraft's own palette, as the plain look draws)
    let fill = color("fills", "color1").unwrap_or(Color32::from_rgb(0x4a, 0x5b, 0xe8));
    let lit = color("accent", "color").unwrap_or(fill);
    let kind = text("fills", "kind");
    let paper = color("fills", "paper").unwrap_or(ground);
    let edge = get("edges", "width")
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
        .min(2.0) as f32;
    let foot = at.max.y - 6.0;
    for (i, high) in [20.0f32, 32.0, 14.0].into_iter().enumerate() {
        let x = at.min.x + 12.0 + 26.0 * i as f32;
        let b = Rect::from_min_max(pos2(x, foot - high), pos2(x + 18.0, foot));
        if text("edges", "shadow") == "hard" {
            p.rect_filled(b.translate(vec2(2.0, 2.0)), CornerRadius::ZERO, ink);
        }
        let on = i == 1;
        let patterned = !on && matches!(kind, "hatched" | "dotted" | "lines" | "bricks");
        let c = if on { lit } else { fill };
        let number = |key: &str| get("bars", key).and_then(Value::as_f64).unwrap_or(0.0);
        let r = (number("round").clamp(0.0, 100.0) * 0.09).round() as u8;
        let round = CornerRadius {
            nw: r,
            ne: r,
            sw: 0,
            se: 0,
        };
        if number("slant") > 0.0 {
            let pts = vec![
                pos2(b.min.x, b.min.y + 3.0),
                pos2(b.max.x, b.min.y - 3.0),
                b.max,
                pos2(b.min.x, b.max.y),
            ];
            p.add(egui::Shape::convex_polygon(pts, c, Stroke::NONE));
            continue;
        }
        p.rect_filled(b, round, if patterned { paper } else { c });
        if patterned {
            let mut y = b.min.y + 3.0;
            while y < b.max.y - 1.0 {
                if kind == "dotted" {
                    for dx in [4.0, 9.0, 14.0] {
                        p.circle_filled(pos2(b.min.x + dx, y), 1.2, c);
                    }
                } else {
                    p.hline(b.x_range().shrink(1.0), y, Stroke::new(1.0, c));
                }
                y += 4.0;
            }
        }
        if edge > 0.0 {
            p.rect_stroke(b, round, Stroke::new(edge, ink), StrokeKind::Inside);
        }
    }
}

/// One identity's tile: its sketch and its name; ringed when the report is drawn in it.
fn tile(ui: &mut Ui, s: &Sample, name: &str, on: bool) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(TILE, Sense::click());
    let p = ui.painter_at(rect.expand(2.0));
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(5), t.hover);
    }
    let at = Rect::from_min_size(rect.min + vec2(6.0, 5.0), vec2(TILE.x - 12.0, 54.0));
    sketch(&p, at, &s.settings, &t);
    if on || resp.has_focus() {
        p.rect_stroke(
            rect.shrink(1.0),
            CornerRadius::same(5),
            Stroke::new(2.0, t.ring),
            StrokeKind::Inside,
        );
    }
    p.text(
        pos2(rect.center().x, at.max.y + 4.0),
        egui::Align2::CENTER_TOP,
        name,
        theme::font(11.0),
        t.text,
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
    resp
}

/// Design › Identity: the big button and its gallery.
pub fn button(app: &mut App, ui: &mut Ui, c: &'static Cmd) {
    let l = app.lang;
    let st = crate::ribbon::state(app, c.id);
    let r = widgets::big_button(ui, c.icon(), c.text(l), st.is_ok()).on_hover_text(c.tooltip(
        l,
        &st,
        app.caps().reserved_keys,
        ui.ctx().os(),
        app.prefs.developer,
    ));
    let tipped = crate::key_tips::button(app, ui, c.id, &r);
    if st.is_err() {
        if tipped {
            // greyed: the command says why in the status bar
            let p = crate::ribbon::prefill(app, c, None);
            crate::ribbon::invoke(app, c.id, p);
        }
        return;
    }
    let (now, kept) = of_report(app);
    let is_now = |name: &str| now.as_deref().unwrap_or(PLAIN) == name;
    let mut picked: Option<(&'static str, Value)> = None;
    crate::key_tips::menu(app, &r, tipped).show(|ui| {
        ui.label(egui::RichText::new(l.t("Ready identities", "Identités prêtes")).font(theme::bold(12.0)));
        egui::Grid::new("bicraft-identity-gallery")
            .spacing(vec2(4.0, 4.0))
            .show(ui, |ui| {
                for (i, s) in samples().iter().enumerate() {
                    if tile(ui, s, label(&s.name, l), is_now(&s.name)).clicked() {
                        picked = Some((COMMAND, json!({"name": s.name})));
                        ui.close();
                    }
                    if i % 3 == 2 {
                        ui.end_row();
                    }
                }
            });
        if !kept.is_empty() {
            ui.separator();
            ui.label(
                egui::RichText::new(l.t("Kept in this report", "Gardées dans ce rapport"))
                    .font(theme::bold(12.0)),
            );
            for name in &kept {
                if ui.selectable_label(is_now(name), name).clicked() {
                    picked = Some((COMMAND, json!({"name": name})));
                    ui.close();
                }
            }
        }
        ui.separator();
        for (id, en, fr) in [
            (
                "identity.save",
                "Save the selected visual's identity…",
                "Enregistrer l'identité du visuel sélectionné…",
            ),
            ("identity.import", "Import an identity…", "Importer une identité…"),
            ("identity.export", "Export an identity…", "Exporter une identité…"),
            (
                "identity.delete",
                "Delete an identity…",
                "Supprimer une identité…",
            ),
        ] {
            if ui.button(l.t(en, fr)).clicked() {
                picked = Some((id, Value::Null));
                ui.close();
            }
        }
    });
    match picked {
        Some((id, Value::Null)) => {
            let start = crate::registry::find(id).map_or(json!({}), |c| crate::ribbon::prefill(app, c, None));
            crate::form::open(app, id, start);
        }
        Some((id, params)) => crate::ribbon::invoke(app, id, params),
        None => {}
    }
}

/// `identity.apply` without an identity (the palette, the control channel) opens its form.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    if id == COMMAND && params.get("name").is_none() && params.get("settings").is_none() {
        crate::form::open(app, id, params.clone());
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ready_identity_has_a_name_in_both_languages() {
        assert_eq!(samples().len(), bicraft_visuals::IDENTITIES.len() + 1);
        for s in samples() {
            assert_ne!(label(&s.name, Lang::Fr), s.name, "{}", s.name);
        }
    }
}
