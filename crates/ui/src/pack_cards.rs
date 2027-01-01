//! The Format tab's Visual cards of BIcraft's chart-pack visuals (G151): one card per format
//! object of the visual's capabilities, built from the snapshot's `chart_pack.cards` (each
//! object and property with its control and its English and French names, the same strings the
//! visual's package carries), so every property the visual reads has a control here and not only
//! in the palette's Format visual. Each control writes its property with one `visual.format`
//! command, and "Default" (an empty box, or Default in a list) removes it so the visual draws its
//! own default; Reset to default clears the whole card with one more. A colour a measure may set
//! row by row has a "Bind to a measure" list under it (the format pane's fx): it writes the
//! measure as a rule on every data point (a data view wildcard selector), as Power BI does.
//! Role: edit visual (ui)

use std::borrow::Cow;

use std::collections::{BTreeMap, BTreeSet};

use egui::{Key, Ui};
use serde_json::{Value, json};

use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets::{self, Why};

/// Most cards and rows read from a snapshot (the pack's largest visual has about 20 and 40).
const MAX_CARDS: usize = 60;
const MAX_ROWS: usize = 120;
/// Longest text a property takes here.
const MAX_TEXT: usize = 200;

/// The display units' list (value, EN, FR), written as a number.
const UNITS: &[(f64, &str, &str)] = &[
    (0.0, "Auto", "Auto"),
    (1.0, "None", "Aucune"),
    (1e3, "Thousands", "Milliers"),
    (1e6, "Millions", "Millions"),
    (1e9, "Billions", "Milliards"),
    (1e12, "Trillions", "Billions"),
];

/// One edit a control committed: its pending key (`object.property`), the value shown until the
/// snapshot catches up, and the `visual.format` parameters (without page and visual).
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub key: Option<String>,
    pub shown: Value,
    pub params: Value,
    /// A file is chosen first, for this property of this object (`crate::pattern_ui`).
    pub file: Option<(String, String)>,
}

/// What the cards read and keep between frames.
pub struct Ctx<'a> {
    pub l: Lang,
    /// The visual's own formatting (`visual.props`).
    pub own: Option<&'a Value>,
    pub pending: &'a BTreeMap<String, Value>,
    pub drafts: &'a mut BTreeMap<String, (String, String)>,
    pub swatches: &'a [String],
    pub visual: &'a str,
    /// Whether `visual.format` can run now.
    pub enabled: bool,
    /// Why it cannot.
    pub why: &'a str,
    /// The model's measures, (table, name), for the fx picker.
    pub measures: &'a [(String, String)],
    /// The colours bound to a measure (the snapshot's `chart_pack.rules`: `{"object.property":
    /// "[Measure]"}`).
    pub rules: Option<&'a Value>,
    /// The settings of the drawing with the theme's (the snapshot's `identity`): what a control of
    /// theirs shows when the visual sets nothing.
    pub drawing: Option<&'a Value>,
    /// The images the report keeps as fills and grounds.
    pub images: &'a [crate::pattern_ui::Held],
    /// The texts among the visual's values, for a motif of each.
    pub values: &'a [String],
}

/// Most measures the fx picker lists.
const MAX_MEASURES: usize = 2000;

/// The model's measures as (table, name), in name order (the snapshot's `model.tables`).
pub fn measures_of(snap: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for t in snap
        .pointer("/model/tables")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(2000)
    {
        for m in t
            .get("measures")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(5000)
        {
            if let Some(n) = m.get("name").and_then(Value::as_str) {
                out.push((s(t, "name").to_string(), n.to_string()));
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out.truncate(MAX_MEASURES);
    out
}

/// The `visual.format` parameters binding colour `object.property` to measure `(table, name)`
/// row by row (none: unbinding it): PBIR's measure expression as the fill, on the entry whose
/// selector is a data view wildcard (every data point), as Desktop writes a conditional colour;
/// `whole`, on the entry without a selector (the visual's one colour).
pub fn fx_params(object: &str, prop: &str, measure: Option<(&str, &str)>, whole: bool) -> Value {
    let value = measure.map_or(Value::Null, |(t, n)| {
        json!({"solid": {"color": {"expr": {"Measure": {
            "Expression": {"SourceRef": {"Entity": t}}, "Property": n}}}}})
    });
    let mut edit = json!({"object": object, "property": prop, "value": value});
    if !whole {
        edit["selector"] = json!({"data": [{"dataViewWildcard": {"matchingOption": 0}}]});
    }
    json!({"objects": [edit]})
}

/// The phrase `en` or `fr` in language `l` (English when the French is missing); in another language, as
/// the visual's own format pane writes it, else as the app does.
fn pick<'v>(l: Lang, en: &'v str, fr: &'v str) -> Cow<'v, str> {
    let own = match l {
        Lang::File(_) => bicraft_render::visual_words::translated(l.tag(), en, fr),
        _ => None,
    };
    own.map_or_else(
        || Cow::Borrowed(l.t(en, if fr.is_empty() { en } else { fr })),
        Cow::Owned,
    )
}

/// The phrase of `v` (its `en` and `fr` keys) in language `l`.
pub(crate) fn word(v: &Value, l: Lang) -> Cow<'_, str> {
    pick(l, s(v, "en"), s(v, "fr"))
}

fn s<'v>(v: &'v Value, k: &str) -> &'v str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// The cards of a visual's snapshot entry (`chart_pack.cards`, or `bicraft_visual.cards` for
/// BIcraft's chart visuals, G146, or `spec_cards` for the Spec visual), when it has some.
pub fn cards_of(v: &Value) -> Option<Vec<Value>> {
    let mut cards = v
        .pointer("/chart_pack/cards")
        .or_else(|| v.pointer("/bicraft_visual/cards"))
        .or_else(|| v.get("spec_cards"))
        .and_then(Value::as_array)
        .filter(|c| !c.is_empty())?
        .clone();
    if v.pointer("/chart_pack/kind").and_then(Value::as_str) == Some("mekko") {
        series_drawn(v, &mut cards);
    }
    if v.pointer("/chart_pack/kind").and_then(Value::as_str) == Some("map") {
        map_rows(v, &mut cards);
    }
    if v.pointer("/chart_pack/kind").and_then(Value::as_str) == Some("scatter") {
        zones_cut(v, &mut cards);
    }
    Some(cards)
}

/// The zones of a Scatter+: which zone has a point on a threshold, in a tip, and the rows of the zones its
/// thresholds cut, as its format pane in Power BI has them (`scatter_visual.ts`); one that is set keeps its row.
fn zones_cut(v: &Value, cards: &mut [Value]) {
    const RULE: &str = "A point on a threshold belongs to the zone to its right, or above it.";
    let set = |k: &str| {
        v.pointer(&format!("/chart_pack/options/{k}"))
            .filter(|x| !x.is_null())
    };
    let columns = v.pointer("/data/columns").and_then(Value::as_array);
    let thresholds = |axis: &str| {
        let role = format!("{axis}Thresholds");
        let of = |c: &&Value| s(c, "role").eq_ignore_ascii_case(&role);
        let measures = columns.into_iter().flatten().filter(of).count();
        let most = bicraft_render::chart_pack::bands::MAX_THRESHOLDS;
        let given = (1..=most).filter(|i| set(&format!("{axis}At{i}")).is_some_and(|k| k != "none"));
        (measures + given.count()).min(most)
    };
    let zones = match (thresholds("x"), thresholds("y")) {
        // the quadrants' own
        (0, 0) if set("quadrants") == Some(&json!(true)) => 4,
        (0, 0) => 0,
        (x, y) => (x + 1) * (y + 1),
    };
    for card in cards {
        let list = match s(card, "object") {
            "zones" => false,
            "zoneList" => true,
            _ => continue,
        };
        let Some(rows) = card.get_mut("props").and_then(Value::as_array_mut) else {
            continue;
        };
        if list {
            rows.retain(|r| {
                let (of, n) =
                    s(r, "name").split_at(s(r, "name").trim_end_matches(|c: char| c.is_ascii_digit()).len());
                let key = match of {
                    "name" => "zoneName",
                    "color" => "zoneColor",
                    _ => "zoneOpacity",
                };
                n.parse::<usize>().is_ok_and(|i| i <= zones) || set(&format!("{key}{n}")).is_some()
            });
        } else if let Some(r) = rows.iter_mut().find(|r| s(r, "name") == "show") {
            r["tip"] = json!([RULE, bicraft_render::visual_words::word("fr", RULE)]);
        }
    }
}

/// The cards of a BIcraft Map: of its density, the rows in use; of the map, its plans' technical names in
/// a tip and, when areas are coloured on Mercator's plan, the plan with true areas offered in one click (`offer`), as its format pane in
/// Power BI does (`map_visual.ts`).
fn map_rows(v: &Value, cards: &mut [Value]) {
    let words = |en: &'static str| {
        [
            en.to_string(),
            bicraft_render::visual_words::word("fr", en).to_string(),
        ]
    };
    let set = |k: &str| {
        let v = v.pointer(&format!("/chart_pack/options/{k}"));
        v.and_then(Value::as_str).unwrap_or("")
    };
    // the density's rows that its look and its colours use, as the packaged visual's pane has them
    let mut own = ["densityLow", "densityMiddle", "densityHigh"].into_iter();
    let own = own.any(|k| !set(k).is_empty());
    let custom = matches!((set("densityRamp"), own), ("custom", _) | ("", true));
    for card in cards.iter_mut().filter(|c| s(c, "object") == "density") {
        if let Some(rows) = card.get_mut("props").and_then(Value::as_array_mut) {
            rows.retain(|r| match s(r, "name") {
                "low" | "middle" | "high" => custom,
                "reach" => set("densityLook") == "halo",
                _ => true,
            });
        }
    }
    for card in cards.iter_mut().filter(|c| s(c, "object") == "map") {
        if let Some(rows) = card.get_mut("props").and_then(Value::as_array_mut) {
            for r in rows.iter_mut().filter(|r| s(r, "name") == "plan") {
                r["tip"] = json!(words(
                    "Familiar: Mercator. Areas compared fairly: Equal Earth. Balanced: Natural Earth. Globe: orthographic."
                ));
            }
        }
        if set("mapStyle") == "areas" && matches!(set("mapPlan"), "" | "mercator") {
            card["offer"] = json!({"name": "plan", "value": "equalEarth", "label": words("Compare areas fairly"),
                "why": words("On the familiar map, countries far from the equator look larger than they are.")});
        }
    }
}

/// The English or the French of a pair.
fn of_pair(v: Option<&Value>, l: Lang) -> Cow<'_, str> {
    let at = |i: usize| v.and_then(|v| v.get(i)).and_then(Value::as_str).unwrap_or("");
    pick(l, at(0), at(1))
}

/// A Marimekko's series listed when it has fewer.
const LEAST_SERIES: usize = 6;

/// Leaves out the colours of the series a Marimekko does not have, past the first
/// [`LEAST_SERIES`], as its format pane in Power BI does (`mekko_visual.ts`); a colour that is set
/// keeps its row.
fn series_drawn(v: &Value, cards: &mut [Value]) {
    let list = |p: &str| v.pointer(p).and_then(Value::as_array).into_iter().flatten();
    let role = list("/data/columns").position(|c| s(c, "role").eq_ignore_ascii_case("series"));
    let names: BTreeSet<String> = role
        .map(|c| {
            list("/data/rows")
                .take(bicraft_render::chart_pack::mekko::MAX_ROWS)
                .filter_map(|r| r.get(c).map(Value::to_string))
                .collect()
        })
        .unwrap_or_default();
    let shown = names.len().max(LEAST_SERIES);
    let set = |i: usize| {
        v.pointer(&format!("/chart_pack/options/color{i}"))
            .is_some_and(|c| !c.is_null())
    };
    for card in cards.iter_mut().filter(|c| s(c, "object") == "colors") {
        if let Some(rows) = card.get_mut("props").and_then(Value::as_array_mut) {
            rows.retain(|r| {
                s(r, "name")
                    .strip_prefix("series")
                    .and_then(|n| n.parse::<usize>().ok())
                    .is_none_or(|i| i <= shown || set(i))
            });
        }
    }
}

/// The colours a measure sets row by row on a visual's snapshot entry (`chart_pack.rules` or
/// `bicraft_visual.rules`: `{"object.property": "[Measure]"}`).
pub fn rules_of(v: &Value) -> Option<&Value> {
    v.pointer("/chart_pack/rules")
        .or_else(|| v.pointer("/bicraft_visual/rules"))
}

/// Whether card `card` matches the search `q` (folded): its title or a row's name.
pub fn matches(card: &Value, q: &str, l: Lang) -> bool {
    let has = |v: &Value| crate::palette::fold(&word(v, l)).contains(q);
    has(card) || rows(card).iter().any(has)
}

fn rows(card: &Value) -> &[Value] {
    card.get("props")
        .and_then(Value::as_array)
        .map_or(&[][..], |r| &r[..r.len().min(MAX_ROWS)])
}

/// A property's value as the visual has it: a colour's hex, a literal's text or number, a plain
/// value (null: not set).
fn plain(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            if let Some(c) = o
                .get("color")
                .or_else(|| o.get("solid").and_then(|x| x.get("color")))
            {
                return match c {
                    Value::String(_) => c.clone(),
                    other => plain(other),
                };
            }
            if let Some(e) = o.get("expr") {
                return plain(e);
            }
            if let Some(l) = o.get("Literal") {
                return plain(&json!({"literal": l.get("Value").cloned().unwrap_or(Value::Null)}));
            }
            match o.get("literal").and_then(Value::as_str) {
                Some("true") => json!(true),
                Some("false") => json!(false),
                Some(t) if t.starts_with('\'') => json!(t.trim_matches('\'')),
                Some(t) => match t.trim_end_matches(['D', 'L', 'M']).parse::<f64>() {
                    Ok(x) if x.is_finite() => json!(x),
                    _ => json!(t),
                },
                None => Value::Null,
            }
        }
        other => other.clone(),
    }
}

/// The current value of `object.property`: the pending one, else the visual's own (null: not
/// set, the visual's default).
pub(crate) fn current(cx: &Ctx<'_>, object: &str, prop: &str) -> Value {
    let key = format!("{object}.{prop}");
    if let Some(v) = cx.pending.get(&key) {
        return v.clone();
    }
    cx.own
        .and_then(|o| o.pointer("/format/objects"))
        .and_then(Value::as_array)
        .and_then(|items| {
            items
                .iter()
                .find(|i| s(i, "object") == object && s(i, "property") == prop && i.get("state").is_none())
        })
        .and_then(|i| i.get("value"))
        .map(plain)
        .or_else(|| {
            let (_, set) = cx.drawing?.as_object()?.iter().find(|(section, _)| {
                object
                    .strip_prefix("id")
                    .is_some_and(|o| o.eq_ignore_ascii_case(section))
            })?;
            set.get(prop).cloned()
        })
        .unwrap_or(Value::Null)
}

/// `cards` as the pane lists them: a setting that another says too only where the visual sets it, one
/// title (the visual's own, or the drawing's when it is switched on), the look last.
fn listed(cx: &Ctx<'_>, cards: &[Value]) -> Vec<Value> {
    let titled = current(cx, "idTitle", "show") == json!(true);
    let heads = cards.iter().any(|c| s(c, "object") == "heading");
    let mut out: Vec<Value> = cards
        .iter()
        .take(MAX_CARDS)
        .filter(|c| match s(c, "object") {
            "heading" => !titled,
            "idTitle" => !heads || titled,
            _ => true,
        })
        .cloned()
        .collect();
    for c in &mut out {
        let object = s(c, "object").to_string();
        if let Some(rows) = c.get_mut("props").and_then(Value::as_array_mut) {
            rows.retain(|r| r.get("said").is_none() || !current(cx, &object, s(r, "name")).is_null());
            rows.retain(|r| crate::pattern_ui::shows(&object, s(r, "name"), |k| current(cx, &object, k)));
            rows.retain(|r| crate::motif_ui::shows(&object, s(r, "name"), |k| current(cx, &object, k)));
        }
    }
    out.retain(|c| !rows(c).is_empty());
    // the visual's first card, then its drawing, the rest and the look
    let first = out.first().map(|c| s(c, "object").to_string());
    out.sort_by_key(|c| match s(c, "object") {
        o if Some(o) == first.as_deref() => 0,
        "style" => 3,
        o if o.starts_with("id") => 1,
        _ => 2,
    });
    out
}

/// The `visual.format` parameters writing `v` (null removes the property; a colour is `{color}`).
pub fn params(object: &str, prop: &str, control: &str, v: &Value) -> Value {
    let value = match (control, v) {
        ("color", Value::String(c)) => json!({ "color": c }),
        _ => v.clone(),
    };
    json!({"objects": [{"object": object, "property": prop, "value": value}]})
}

/// The `visual.format` parameters putting every property of `card` back to its default.
pub fn reset(card: &Value) -> Value {
    let object = s(card, "object");
    let items: Vec<Value> = rows(card)
        .iter()
        .map(|r| json!({"object": object, "property": s(r, "name"), "value": null}))
        .collect();
    json!({ "objects": items })
}

/// Draws the cards (those matching `query` when it is not empty), each open when its key is in
/// `open`; returns the edits committed this frame.
pub fn ui(
    ui: &mut Ui,
    cx: &mut Ctx<'_>,
    cards: &[Value],
    open: &mut BTreeSet<String>,
    query: &str,
) -> Vec<Edit> {
    let mut out = Vec::new();
    let l = cx.l;
    let mut shown = 0;
    let cards = listed(cx, cards);
    for card in &cards {
        if !query.is_empty() && !matches(card, query, l) {
            continue;
        }
        shown += 1;
        let object = s(card, "object");
        let key = format!("pack:{object}");
        let title = word(card, l).to_string();
        let is_open = !query.is_empty() || open.contains(&key);
        let t = Tokens::get(ui.ctx());
        egui::Frame::NONE
            .stroke(egui::Stroke::new(1.0, t.card_border))
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::symmetric(6, 4))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                if widgets::section(ui, &title, is_open) != is_open {
                    if open.contains(&key) {
                        open.remove(&key);
                    } else {
                        open.insert(key.clone());
                    }
                }
                if !is_open {
                    return;
                }
                let r = ui.add_enabled_ui(cx.enabled, |ui| {
                    for r in rows(card) {
                        if let Some(e) = row_ui(ui, cx, object, &title, r) {
                            out.push(e);
                        }
                    }
                    sample_ui(ui, cx, object);
                    if let Some(o) = card.get("offer") {
                        out.extend(offer_ui(ui, cx, object, o));
                    }
                    let label = l.t("Reset to default", "Rétablir les valeurs par défaut");
                    let b = ui.add(
                        egui::Button::new(egui::RichText::new(label).small().color(t.contextual))
                            .frame(false),
                    );
                    let a11y = format!("{label} {title}");
                    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, cx.enabled, &a11y));
                    if b.clicked() {
                        out.push(Edit {
                            key: None,
                            shown: Value::Null,
                            params: reset(card),
                            file: None,
                        });
                    }
                });
                r.response.why(cx.enabled, cx.why);
            });
        ui.add_space(4.0);
    }
    if shown == 0 && !query.is_empty() {
        let t = Tokens::get(ui.ctx());
        ui.label(
            egui::RichText::new(l.t("No card matches.", "Aucune carte ne correspond.")).color(t.text_dim),
        );
    }
    out
}

/// Under the rows of an image of one's own, how it is laid.
fn sample_ui(ui: &mut Ui, cx: &Ctx<'_>, object: &str) {
    // (a slider moves the sample before it is let go)
    let get = |prop: &str| {
        let moving = cx
            .drafts
            .get(&format!("{object}.{prop}"))
            .filter(|d| d.0 == cx.visual);
        match moving.and_then(|d| d.1.parse::<f64>().ok()) {
            Some(x) => json!(x),
            None => current(cx, object, prop),
        }
    };
    let first_color = || match current(cx, "idFills", "color1").as_str() {
        Some(c) => c.to_string(),
        None => cx.swatches.first().cloned().unwrap_or_else(|| "#1F1E1C".into()),
    };
    if object == "idFills" && get("kind") == json!("motif") {
        crate::motif_ui::sample(ui, cx.l, object, cx.images, get, &first_color());
        return;
    }
    if object == "idGround" && !get("image").is_string() {
        let paper = get("color");
        let paper = paper.as_str().unwrap_or("#FFFFFF");
        crate::motif_ui::sample(ui, cx.l, object, cx.images, get, paper);
        return;
    }
    let first = if object == "idFills" { "image1" } else { "image" };
    let name = current(cx, object, first);
    let Some(h) = cx.images.iter().find(|h| Some(h.name.as_str()) == name.as_str()) else {
        return;
    };
    if !crate::pattern_ui::names_image(object, first)
        || (object == "idFills" && current(cx, object, "kind") != json!("image"))
    {
        return;
    }
    let color = |object: &str, prop: &str| current(cx, object, prop).as_str().and_then(crate::themes_ui::hex);
    let ink = first_color();
    let paper = color("idGround", "color").unwrap_or(egui::Color32::WHITE);
    crate::pattern_ui::sample(ui, cx.l, h, get, &ink, paper);
}

/// What a card offers to set in one click, and why; the edit once it is taken.
fn offer_ui(ui: &mut Ui, cx: &Ctx<'_>, object: &str, o: &Value) -> Option<Edit> {
    let (label, why) = (of_pair(o.get("label"), cx.l), of_pair(o.get("why"), cx.l));
    let (prop, value) = (s(o, "name"), o.get("value")?);
    let key = format!("{object}.{prop}");
    if cx.pending.contains_key(&key) {
        return None;
    }
    let t = Tokens::get(ui.ctx());
    ui.label(egui::RichText::new(why).small().color(t.text_dim));
    ui.button(label).clicked().then(|| Edit {
        key: Some(key),
        params: params(object, prop, "choice", value),
        shown: value.clone(),
        file: None,
    })
}

/// One row: its name and its control; the edit it committed.
fn row_ui(ui: &mut Ui, cx: &mut Ctx<'_>, object: &str, title: &str, r: &Value) -> Option<Edit> {
    let l = cx.l;
    let prop = s(r, "name");
    let control = s(r, "control");
    let label = word(r, l).to_string();
    let name = format!("{title} {label}");
    let key = format!("{object}.{prop}");
    let cur = current(cx, object, prop);
    let mut picked: Option<Value> = None;
    let mut file = false;
    ui.horizontal(|ui| {
        let head = ui.label(egui::RichText::new(&label).small());
        let tip = of_pair(r.get("tip"), l);
        if !tip.is_empty() {
            head.on_hover_text(tip);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if crate::pattern_ui::names_image(object, prop) {
                match crate::pattern_ui::row(ui, l, &key, &name, &cur, cx.images) {
                    Some(crate::pattern_ui::Picked::Kept(v)) => picked = Some(v),
                    Some(crate::pattern_ui::Picked::File) => file = true,
                    None => {}
                }
                return;
            }
            if crate::motif_ui::is(object, prop) {
                match crate::motif_ui::row(ui, l, object, &name, &cur, cx.images, cx.values) {
                    Some(crate::motif_ui::Picked::Chosen(v)) => picked = Some(v),
                    Some(crate::motif_ui::Picked::File) => file = true,
                    None => {}
                }
                return;
            }
            picked = control_ui(ui, cx, &key, control, r, &cur, &name);
        });
    });
    let fx = r.get("fx").unwrap_or(&Value::Null);
    if (fx == &json!(true) || fx == &json!("whole"))
        && let Some(e) = fx_ui(ui, cx, (object, prop), &name, fx != &json!(true))
    {
        return Some(e);
    }
    if file {
        return Some(Edit {
            key: None,
            shown: Value::Null,
            params: Value::Null,
            file: Some((object.to_string(), prop.to_string())),
        });
    }
    let v = picked?;
    Some(Edit {
        key: Some(key),
        params: params(object, prop, control, &v),
        shown: v,
        file: None,
    })
}

/// A colour's "Bind to a measure" list: Default (no measure) first, then the model's measures;
/// the edit it committed. `whole`: for the whole visual, not row by row.
fn fx_ui(
    ui: &mut Ui,
    cx: &mut Ctx<'_>,
    (object, prop): (&str, &str),
    row: &str,
    whole: bool,
) -> Option<Edit> {
    let l = cx.l;
    let key = format!("{object}.{prop}#fx");
    let cur = cx.pending.get(&key).cloned().unwrap_or_else(|| {
        cx.rules
            .and_then(|r| r.get(format!("{object}.{prop}")))
            .cloned()
            .unwrap_or(Value::Null)
    });
    let label = l.t("Bind to a measure", "Lier à une mesure");
    let name = format!("{row} {label}");
    let items: Vec<(Value, String)> = cx
        .measures
        .iter()
        .map(|(_, n)| {
            let shown = format!("[{n}]");
            (json!(shown), shown)
        })
        .collect();
    let mut picked: Option<Value> = None;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).small());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            picked = choose(ui, l, &key, &name, &items, &cur);
        });
    });
    let v = picked?;
    let measure = v.as_str().and_then(|shown| {
        cx.measures
            .iter()
            .find(|(_, n)| format!("[{n}]") == shown)
            .map(|(t, n)| (t.as_str(), n.as_str()))
    });
    Some(Edit {
        key: Some(key),
        params: fx_params(object, prop, measure, whole),
        shown: v,
        file: None,
    })
}

/// A list with Default (null) first, then `items` (value, name); the value picked this frame.
fn choose(
    ui: &mut Ui,
    l: Lang,
    key: &str,
    name: &str,
    items: &[(Value, String)],
    cur: &Value,
) -> Option<Value> {
    let default = l.t("Default", "Par défaut").to_string();
    let same = |v: &Value| match (v.as_f64(), cur.as_f64()) {
        (Some(a), Some(b)) => a == b,
        _ => v == cur,
    };
    let shown = items
        .iter()
        .find(|(v, _)| same(v))
        .map_or(default.clone(), |(_, d)| d.clone());
    let mut pick = None;
    let resp = egui::ComboBox::from_id_salt(("bicraft-pack-choice", key))
        .selected_text(crate::app::clip(&shown, 22))
        .width(118.0)
        .show_ui(ui, |ui| {
            if ui.selectable_label(cur.is_null(), &default).clicked() && !cur.is_null() {
                pick = Some(Value::Null);
            }
            for (v, d) in items {
                if ui.selectable_label(same(v), d).clicked() && !same(v) {
                    pick = Some(v.clone());
                }
            }
        });
    resp.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
    pick
}

fn control_ui(
    ui: &mut Ui,
    cx: &mut Ctx<'_>,
    key: &str,
    control: &str,
    r: &Value,
    cur: &Value,
    name: &str,
) -> Option<Value> {
    let l = cx.l;
    match control {
        "color" => {
            crate::format_pane::pick_color(ui, l, cx.swatches, cx.drafts, cx.visual, key, name, cur, name)
                .map(|c| json!(c))
        }
        "percent" => {
            let unset = r.get("unset").and_then(Value::as_f64).unwrap_or(0.0);
            let now = cur.as_f64().unwrap_or(unset).clamp(0.0, 100.0);
            let mut x = cx
                .drafts
                .get(key)
                .filter(|d| d.0 == cx.visual)
                .and_then(|d| d.1.parse::<f64>().ok())
                .unwrap_or(now);
            ui.spacing_mut().slider_width = 70.0;
            // (a rail to be seen on the card)
            let t = Tokens::get(ui.ctx());
            ui.visuals_mut().widgets.inactive.bg_fill = t.border;
            let resp = ui.add(
                egui::Slider::new(&mut x, 0.0..=100.0)
                    .step_by(1.0)
                    .max_decimals(0)
                    .trailing_fill(true)
                    .suffix(" %"),
            );
            resp.widget_info(|| egui::WidgetInfo::slider(true, x, name));
            let busy = resp.dragged() || (resp.has_focus() && !resp.changed());
            if busy && (x - now).abs() > f64::EPSILON {
                cx.drafts.insert(key.into(), (cx.visual.into(), x.to_string()));
                return None;
            }
            if resp.dragged() {
                return None;
            }
            cx.drafts.remove(key);
            ((x - now).abs() > f64::EPSILON).then(|| json!(x.round()))
        }
        "bool" => {
            let items = [
                (json!(true), l.t("On", "Activé").to_string()),
                (json!(false), l.t("Off", "Désactivé").to_string()),
            ];
            choose(ui, l, key, name, &items, cur)
        }
        "units" => {
            let items: Vec<(Value, String)> = UNITS
                .iter()
                .map(|&(v, en, fr)| (json!(v), pick(l, en, fr).to_string()))
                .collect();
            choose(ui, l, key, name, &items, cur)
        }
        "choice" => {
            let items: Vec<(Value, String)> = r
                .get("items")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(MAX_ROWS)
                .map(|i| {
                    let at = |k: usize| i.get(k).and_then(Value::as_str).unwrap_or("");
                    (json!(at(0)), pick(l, at(1), at(2)).to_string())
                })
                .collect();
            choose(ui, l, key, name, &items, cur)
        }
        _ => text_box(ui, cx, key, control, cur, name),
    }
}

/// Numbers, sizes, text and fonts: a box committed on Enter or when it loses the focus (Escape
/// keeps the value, an empty box puts the default back, a number that does not read is refused).
fn text_box(
    ui: &mut Ui,
    cx: &mut Ctx<'_>,
    key: &str,
    control: &str,
    cur: &Value,
    name: &str,
) -> Option<Value> {
    let numeric = matches!(control, "number" | "size");
    let now = match cur {
        Value::String(t) => t.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    let visual = cx.visual.to_string();
    let entry = cx
        .drafts
        .entry(key.to_string())
        .or_insert_with(|| (visual.clone(), now.clone()));
    if entry.0 != visual {
        *entry = (visual, now.clone());
    }
    let hint = cx.l.t("Default", "Par défaut");
    let resp = ui.add(
        crate::text_box::TextEdit::singleline(&mut entry.1)
            .hint_text(hint)
            .char_limit(MAX_TEXT)
            .desired_width(if numeric { 70.0 } else { 140.0 }),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    if !resp.lost_focus() {
        if !resp.has_focus() {
            entry.1 = now;
        }
        return None;
    }
    let typed = entry.1.trim().to_string();
    if ui.input(|i| i.key_pressed(Key::Escape)) || typed == now {
        entry.1 = now;
        return None;
    }
    if typed.is_empty() {
        return (!cur.is_null()).then_some(Value::Null);
    }
    if !numeric {
        return Some(json!(typed));
    }
    match typed.replace(',', ".").parse::<f64>() {
        Ok(x) if x.is_finite() && cur.as_f64() != Some(x) => Some(json!(x)),
        _ => {
            entry.1 = now;
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A Marimekko's Colors card lists its series, six at least, and a colour that is set (G109).
    #[test]
    fn a_marimekko_lists_the_colours_of_its_series() {
        let props: Vec<Value> = (1..=20)
            .map(|i| json!({"name": format!("series{i}"), "control": "color"}))
            .chain([json!({"name": "default", "control": "color"})])
            .collect();
        let listed = |series: usize, options: Value| -> Vec<String> {
            let rows: Vec<Value> = (0..40)
                .map(|i| json!(["A", format!("S{}", i % series), 1]))
                .collect();
            let v = json!({
                "chart_pack": {"kind": "mekko", "options": options, "cards": [{"object": "colors", "props": props}]},
                "data": {"columns": [{"role": "category"}, {"role": "Series"}, {"role": "value"}], "rows": rows}});
            let cards = cards_of(&v).unwrap();
            rows_names(&cards[0])
        };
        assert_eq!(listed(2, json!({})).len(), 6 + 1);
        assert_eq!(listed(9, json!({})).len(), 9 + 1);
        let set = listed(2, json!({"color12": "#112233"}));
        assert!(
            set.len() == 6 + 2 && set.contains(&"series12".to_string()),
            "{set:?}"
        );
    }

    /// A Scatter+ lists the zones its thresholds cut, set in the pane or by a measure, and one that is set.
    #[test]
    fn a_scatter_lists_the_zones_it_has() {
        let props: Vec<Value> = (1..=25)
            .flat_map(|i| {
                ["name", "color", "opacity"].map(|k| json!({"name": format!("{k}{i}"), "control": "text"}))
            })
            .collect();
        let listed = |options: Value, columns: Value| -> usize {
            let v = json!({
                "chart_pack": {"kind": "scatter", "options": options, "cards": [{"object": "zoneList", "props": props}]},
                "data": {"columns": columns, "rows": []}});
            rows(&cards_of(&v).unwrap()[0]).len()
        };
        let none = || json!([{"role": "x"}]);
        assert_eq!(listed(json!({}), none()), 0);
        assert_eq!(listed(json!({"zoneName7": "Kept"}), none()), 1);
        assert_eq!(listed(json!({"quadrants": true}), none()), 4 * 3);
        assert_eq!(
            listed(json!({"xAt1": "value", "yAt2": "median", "yAt4": "none"}), none()),
            4 * 3
        );
        let measures = json!([{"role": "yThresholds"}, {"role": "ythresholds"}]);
        assert_eq!(listed(json!({"xAt1": "average"}), measures), 6 * 3);
    }

    /// A map's density lists the colours of one's own once they are asked for, and the reach of its halo.
    #[test]
    fn a_density_lists_the_rows_in_use() {
        let props: Vec<Value> = [
            "look", "ramp", "low", "middle", "high", "steps", "size", "reach", "by",
        ]
        .iter()
        .map(|n| json!({"name": n}))
        .collect();
        let listed = |options: Value| -> Vec<String> {
            let v = json!({"chart_pack": {"kind": "map", "options": options,
                "cards": [{"object": "density", "props": props}]}});
            rows_names(&cards_of(&v).unwrap()[0])
        };
        assert_eq!(listed(json!({})), ["look", "ramp", "steps", "size", "by"]);
        assert_eq!(
            listed(json!({"densityRamp": "custom", "densityLook": "halo"})).len(),
            9
        );
        assert_eq!(listed(json!({"densityHigh": "#112233"})).len(), 8);
        assert_eq!(
            listed(json!({"densityHigh": "#112233", "densityRamp": "warm"})).len(),
            5
        );
    }

    fn rows_names(card: &Value) -> Vec<String> {
        rows(card).iter().map(|r| s(r, "name").to_string()).collect()
    }
}
