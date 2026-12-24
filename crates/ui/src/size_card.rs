//! The Format pane's General › Size and position card (G222): the selected visuals' (or group's)
//! X, Y, width and height in report pixels, a box each, and a lock-aspect toggle. With several
//! visuals a box shows the value they share, or Mixed. An edit is one `visual.move` over all of
//! them with `within_page` (one undo step, all or nothing); a value the engine refuses (off the
//! page, too large) leaves them as they were and the card says why. Tab reaches each box, Enter
//! commits, Escape restores. The toggle is view state: it is not written to the file.
//! Role: edit visual layout (ui)

use std::collections::BTreeMap;

use egui::{Key, RichText, Ui};
use serde_json::{Value, json};

use crate::app::clip;
use crate::i18n::Lang;
use crate::theme::Tokens;

/// The card's key in the Format pane's set of open cards.
pub const KEY: &str = "sizePosition";

/// The card's view state (pure UI).
#[derive(Debug, Default)]
pub struct SizeUi {
    /// Text being typed in a box: field → (visuals it was typed for, text).
    drafts: BTreeMap<&'static str, (String, String)>,
    /// A value sent and not answered yet, shown meanwhile: field → text.
    pending: BTreeMap<&'static str, String>,
    /// Whether a new width or height keeps each visual's aspect ratio.
    pub lock_aspect: bool,
    /// Why the last edit was refused (the engine's reason, or a box that holds no number).
    pub said: Option<String>,
}

/// One box: its field (`visual.move`'s key), its index in [`rect_of`]'s rectangle, English and
/// French label.
const FIELDS: [(&str, usize, &str, &str); 4] = [
    ("width", 2, "Width", "Largeur"),
    ("height", 3, "Height", "Hauteur"),
    ("x", 0, "X position", "Position X"),
    ("y", 1, "Y position", "Position Y"),
];

/// The card's title.
pub fn title(l: Lang) -> &'static str {
    l.t("Size and position", "Taille et position")
}

/// Whether the card matches the Format pane's search `q` (folded): its title or a box's label.
pub fn matches(q: &str, l: Lang) -> bool {
    let has = |s: &str| crate::palette::fold(s).contains(q);
    has(title(l)) || FIELDS.iter().any(|(_, _, en, fr)| has(l.t(en, fr)))
}

/// The rectangle `[x, y, width, height]` of a visual's snapshot entry.
pub fn rect_of(v: &Value) -> Option<[f64; 4]> {
    let n = |k: &str| v.get(k).and_then(Value::as_f64).filter(|x| x.is_finite());
    Some([n("x")?, n("y")?, n("width")?, n("height")?])
}

/// A number as a box shows it: whole, or with at most two decimals.
fn shown(x: f64) -> String {
    let r = (x * 100.0).round() / 100.0;
    if r.fract() == 0.0 {
        format!("{r:.0}")
    } else {
        let s = format!("{r:.2}");
        s.trim_end_matches('0').to_string()
    }
}

/// The value the visuals share at index `i` of their rectangles, `None` when it differs (Mixed).
fn shared(rects: &[(String, [f64; 4])], i: usize) -> Option<f64> {
    let mut it = rects.iter().filter_map(|(_, r)| r.get(i).copied());
    let first = it.next()?;
    it.all(|x| (x - first).abs() < 1e-6).then_some(first)
}

/// The rows of `visual.move` that give every visual of `rects` the value `x` for `field`; with
/// `lock`, a new width or height keeps each visual's aspect ratio.
fn rows(rects: &[(String, [f64; 4])], field: &str, x: f64, lock: bool) -> Vec<Value> {
    rects
        .iter()
        .map(|(name, [_, _, w, h])| {
            let mut row = json!({ "visual": name, field: x });
            if lock && *w > 0.0 && *h > 0.0 {
                match field {
                    "width" => row["height"] = json!(*h * x / *w),
                    "height" => row["width"] = json!(*w * x / *h),
                    _ => {}
                }
            }
            row
        })
        .collect()
}

/// Takes in the answer of the card's `visual.move`: a refusal stays shown in the card.
pub fn answer(s: &mut SizeUi, r: &Result<Value, String>) {
    s.pending.clear();
    s.said = r.as_ref().err().map(|e| format!("✕ {}", clip(e, 300)));
}

/// The card, as the Format pane's other cards: its header, then when `open` its rows ([`ui`]).
/// Returns whether the header was clicked (open or close it) and the edit's `visuals`.
pub fn card(
    ui: &mut Ui,
    l: Lang,
    s: &mut SizeUi,
    rects: &[(String, [f64; 4])],
    st: &Result<(), String>,
    open: bool,
) -> (bool, Option<Vec<Value>>) {
    let t = Tokens::get(ui.ctx());
    let mut toggled = false;
    let mut out = None;
    egui::Frame::NONE
        .stroke(egui::Stroke::new(1.0, t.card_border))
        .corner_radius(egui::CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(6, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            toggled = crate::widgets::section(ui, title(l), open) != open;
            if open {
                out = self::ui(ui, l, s, rects, st);
            }
        });
    ui.add_space(4.0);
    (toggled, out)
}

/// The card's rows (the card is open): a box per field and the lock-aspect toggle, for the
/// visuals `rects` (name, rectangle; the primary one first). `st` says whether `visual.move` can
/// run now. Returns the `visuals` of the `visual.move` an edit asks for.
pub fn ui(
    ui: &mut Ui,
    l: Lang,
    s: &mut SizeUi,
    rects: &[(String, [f64; 4])],
    st: &Result<(), String>,
) -> Option<Vec<Value>> {
    let t = Tokens::get(ui.ctx());
    let enabled = st.is_ok();
    let mixed_word = l.t("Mixed", "Mixte");
    let of: String = rects
        .iter()
        .map(|(n, _)| n.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let mut out = None;
    let r = ui.add_enabled_ui(enabled, |ui| {
        egui::Grid::new("bicraft-size-position")
            .num_columns(2)
            .spacing([8.0, 4.0])
            .show(ui, |ui| {
                for (field, i, en, fr) in FIELDS.iter() {
                    let label = l.t(en, fr);
                    let value = shared(rects, *i);
                    let now = s
                        .pending
                        .get(field)
                        .cloned()
                        .or_else(|| value.map(shown))
                        .unwrap_or_default();
                    let mixed = value.is_none() && !s.pending.contains_key(field);
                    let (label, name) = if mixed {
                        (
                            format!("{label} · {mixed_word}"),
                            format!("{label}, {mixed_word}"),
                        )
                    } else {
                        (label.to_string(), label.to_string())
                    };
                    ui.label(RichText::new(&label).small().color(t.text_dim));
                    let entry = s.drafts.entry(field).or_insert_with(|| (of.clone(), now.clone()));
                    if entry.0 != of {
                        *entry = (of.clone(), now.clone());
                    }
                    let mut edit = crate::text_box::TextEdit::singleline(&mut entry.1)
                        .id_salt(("bicraft-size-field", *field))
                        .char_limit(24)
                        .desired_width(90.0);
                    if mixed {
                        edit = edit.hint_text(mixed_word);
                    }
                    let r = ui.add(edit);
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, enabled, &name));
                    ui.end_row();
                    let mut typed = None;
                    if r.lost_focus() {
                        if ui.input(|inp| inp.key_pressed(Key::Escape)) {
                            entry.1 = now;
                        } else if entry.1.trim() != now {
                            typed = Some(entry.1.trim().to_string());
                        }
                    } else if !r.has_focus() {
                        entry.1 = now;
                    }
                    let Some(text) = typed else { continue };
                    match text
                        .replace(',', ".")
                        .parse::<f64>()
                        .ok()
                        .filter(|x| x.is_finite())
                    {
                        Some(x) => {
                            s.said = None;
                            s.pending.insert(field, shown(x));
                            out = Some(rows(rects, field, x, s.lock_aspect));
                        }
                        None => {
                            s.drafts.remove(field);
                            s.said = Some(crate::tr!(
                                l,
                                "✕ {label}: type a number of report pixels",
                                "✕ {label} : tapez un nombre de pixels du rapport",
                                label
                            ));
                        }
                    }
                }
            });
        let name = l.t("Lock aspect ratio", "Verrouiller les proportions");
        ui.checkbox(&mut s.lock_aspect, name);
    });
    crate::panes::reason(r.response, l, st);
    if let Err(why) = st {
        ui.label(
            RichText::new(crate::tr!(
                l,
                "Unavailable: {why}",
                "Indisponible : {why}",
                why = clip(why, 120)
            ))
            .small()
            .color(t.text_faint),
        );
    }
    if let Some(said) = &s.said {
        let r = ui.label(RichText::new(said).small().color(t.err_text));
        crate::keyboard::live_region(ui.ctx(), r.id, said);
    }
    out
}
