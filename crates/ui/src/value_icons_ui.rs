//! Icons of the values (docs/formats/visual-identity.md, "Icons"): the window where each value of one of
//! BIcraft's visuals is given its icon and its colour. The values are those the visual shows; Propose
//! finds icons by their words, in seven languages, and puts none before Apply is clicked. Apply runs
//! `visual.icons`; how the icons look (place, size, colour, disc) is in the Format pane's Icons card. Under
//! the values are the rules by the figures: the first that is true of a value's figure gives its icon. An
//! icon is one of Lucide's or an image of the report's own (`crate::pattern_ui`).
//!
//! Role: edit png (ui)

use egui::{Color32, RichText, Ui, vec2};
use serde_json::{Map, Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::icon_gallery::{hex_color, swatch, swatches, thumbnail, tile};
use crate::ribbon::VisualSel;
use crate::theme::Tokens;
use crate::widgets;

pub const COMMAND: &str = "visual.icons";
/// Most values listed, as many as a visual keeps icons for.
const MAX_VALUES: usize = 200;
/// Most icons drawn at once.
const MAX_SHOWN: usize = 96;
/// The side of an icon in the list of the values.
const SMALL: f32 = 18.0;

/// Most rules a visual keeps.
const MAX_RULES: usize = 20;
/// The tests of a rule: as the command names them, in words, and how many numbers they take.
const TESTS: [(&str, &str, &str, usize); 5] = [
    ("under", "Under", "Sous", 1),
    ("over", "Over", "Au-dessus de", 1),
    ("between", "Between", "Entre", 2),
    ("under_target", "Under its target", "Sous sa cible", 0),
    ("over_target", "Over its target", "Au-dessus de sa cible", 0),
];

/// One line: a value or a rule, its icon and the icon's colour.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// `None`: the values without one of their own, or a rule.
    pub value: Option<String>,
    pub icon: Option<String>,
    /// An image of the report in place of an icon.
    pub image: Option<String>,
    pub color: Option<String>,
    pub rule: Option<Rule>,
}

/// What a rule asks of a value's figure.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub test: String,
    pub n: f64,
    pub to: f64,
}

impl Row {
    /// The icon as the command takes it; `None` without one.
    fn chosen(&self) -> Option<Value> {
        if let Some(i) = &self.image {
            return Some(json!({"image": i}));
        }
        let mut x = json!({"icon": self.icon.as_ref()?});
        if let Some(c) = &self.color {
            x["color"] = json!(c);
        }
        Some(x)
    }

    /// The rule as the command takes it.
    fn ruled(&self) -> Option<Value> {
        let r = self.rule.as_ref()?;
        let mut x = self.chosen()?;
        x["if"] = json!(r.test);
        let numbers = TESTS.iter().find(|t| t.0 == r.test).map_or(0, |t| t.3);
        for (k, n) in [("n", r.n), ("to", r.to)].into_iter().take(numbers) {
            x[k] = json!(n);
        }
        Some(x)
    }

    fn bare(&mut self) {
        (self.icon, self.image, self.color) = (None, None, None);
    }
}

/// An image file chosen here, sent when Apply is clicked.
#[derive(Debug, Clone, PartialEq)]
struct File {
    name: String,
    data: Option<String>,
    path: Option<String>,
}

/// The open window.
#[derive(Debug, Clone, PartialEq)]
pub struct Icons {
    pub sel: VisualSel,
    /// The values, then the rules.
    pub rows: Vec<Row>,
    /// What the visual had, to send only what changed.
    was: Vec<Row>,
    pub current: usize,
    pub query: String,
    pub problem: Option<String>,
    files: Vec<File>,
    /// A file is to be chosen.
    file: bool,
    focus: bool,
}

/// The texts among the values the visual `v` shows, each once.
pub fn values_of(v: &Value) -> Vec<String> {
    let list = |p: &str| {
        v.pointer(p)
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
    };
    let columns: Vec<bool> = list("/data/columns")
        .iter()
        .map(|c| c.get("kind").and_then(Value::as_str) != Some("measure"))
        .collect();
    let mut out: Vec<String> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (i, _) in columns.iter().enumerate().filter(|(_, c)| **c) {
        for t in list("/data/rows")
            .iter()
            .filter_map(|r| r.get(i)?.as_str())
            .filter(|t| !t.trim().is_empty())
        {
            if out.len() < MAX_VALUES && seen.insert(t.trim().to_lowercase()) {
                out.push(t.to_string());
            }
        }
    }
    out
}

/// The rows of the visual `v`: the values without one of their own first, then each value.
fn rows_of(v: &Value) -> Vec<Row> {
    let kept: Value = v
        .pointer("/identity/icons/list")
        .and_then(Value::as_str)
        .and_then(|t| serde_json::from_str(t).ok())
        .unwrap_or_default();
    let row = |value: Option<String>, x: Option<&Value>| {
        let text = |k: &str| x.and_then(|x| x.get(k)?.as_str()).map(str::to_string);
        Row {
            value,
            icon: text("icon"),
            image: text("image"),
            color: text("color"),
            rule: None,
        }
    };
    let of = kept
        .get("of")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let mut out = vec![row(None, kept.get("others"))];
    let values = values_of(v);
    // (a value the filters hide keeps its icon, and its line here)
    let hidden: Vec<String> = of
        .keys()
        .filter(|k| !values.iter().any(|x| same(x, k)))
        .cloned()
        .collect();
    for name in values.into_iter().chain(hidden).take(MAX_VALUES) {
        let x = of.iter().find(|(k, _)| same(k, &name)).map(|(_, x)| x.clone());
        out.push(row(Some(name), x.as_ref()));
    }
    let rules = kept.get("rules").and_then(Value::as_array);
    for x in rules.into_iter().flatten().take(MAX_RULES) {
        let n = |k: &str| x.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let test = x.get("if").and_then(Value::as_str).unwrap_or("under");
        out.push(Row {
            rule: Some(Rule {
                test: test.to_string(),
                n: n("n"),
                to: n("to"),
            }),
            ..row(None, Some(x))
        });
    }
    out
}

/// Opens the window on the visual `sel`, or says why it cannot.
pub fn open(app: &mut App, sel: Option<VisualSel>) {
    let l = app.lang;
    let found = sel.or_else(|| app.cmd.visual.clone()).and_then(|sel| {
        Some((
            crate::rich::snap_visual(app, &sel.page, &sel.visual)?.clone(),
            sel,
        ))
    });
    let Some((v, sel)) = found.filter(|(v, _)| takes_icons(v)) else {
        app.status = l
            .t(
                "Select one of BIcraft's visuals whose values have names first.",
                "Sélectionnez d'abord un visuel de BIcraft dont les valeurs ont des noms.",
            )
            .into();
        return;
    };
    let rows = rows_of(&v);
    app.cmd.value_icons = Some(Icons {
        sel,
        current: usize::from(rows.len() > 1),
        was: rows.clone(),
        rows,
        query: String::new(),
        problem: None,
        files: Vec::new(),
        file: false,
        focus: true,
    });
}

/// Whether the visual `v` has the Icons card.
pub fn takes_icons(v: &Value) -> bool {
    crate::pack_cards::cards_of(v).is_some_and(|l| {
        l.iter()
            .any(|c| c.get("object").and_then(Value::as_str) == Some("idIcons"))
    })
}

/// The ribbon's button and the palette run `visual.icons` without anything to set: the window opens instead.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    let set = params.as_object().is_some_and(|o| {
        o.iter()
            .any(|(k, v)| !matches!(k.as_str(), "page" | "visual") && !v.is_null())
    });
    if id != COMMAND || set {
        return false;
    }
    let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    let sel = text("page")
        .zip(text("visual"))
        .map(|(page, visual)| VisualSel { page, visual });
    open(app, sel);
    true
}

/// The command for what changed; `None` when nothing did.
pub fn call(w: &Icons) -> Option<Call> {
    let mut p = json!({"page": w.sel.page, "visual": w.sel.visual});
    let mut values = Map::new();
    let of_values = |l: &[Row]| l.iter().filter(|r| r.rule.is_none()).cloned().collect::<Vec<_>>();
    for (now, was) in of_values(&w.rows).iter().zip(&of_values(&w.was)) {
        if now == was {
            continue;
        }
        let x = now.chosen().unwrap_or(Value::Null);
        match &now.value {
            Some(v) => {
                values.insert(v.clone(), x);
            }
            None => p["others"] = x,
        }
    }
    let rules = |l: &[Row]| l.iter().filter_map(Row::ruled).collect::<Vec<_>>();
    let now = rules(&w.rows);
    if now != rules(&w.was) {
        p["rules"] = json!(now);
    }
    if values.is_empty() && p.get("others").is_none() && p.get("rules").is_none() {
        return None;
    }
    if !values.is_empty() {
        p["values"] = Value::Object(values);
    }
    let used = |f: &&File| w.rows.iter().any(|r| r.image.as_ref() == Some(&f.name));
    for f in w.files.iter().filter(used) {
        let (key, x) = match (&f.data, &f.path) {
            (Some(d), _) => ("image_data", json!({"name": f.name, "data": d})),
            (None, Some(path)) => ("images", json!(path)),
            (None, None) => continue,
        };
        if !p.get(key).is_some_and(Value::is_array) {
            p[key] = json!([]);
        }
        if let Some(l) = p.get_mut(key).and_then(Value::as_array_mut) {
            l.push(x);
        }
    }
    Some(Call {
        id: COMMAND,
        params: p,
    })
}

/// Gives the values without an icon the one their words propose; how many it found.
pub fn propose(w: &mut Icons) -> usize {
    let mut n = 0;
    for r in w.rows.iter_mut().filter(|r| r.chosen().is_none()) {
        if let Some(i) = r.value.as_deref().and_then(bicraft_lucide::propose) {
            r.icon = Some(i.name.clone());
            n += 1;
        }
    }
    n
}

/// An image file was chosen for the line the window is on.
pub fn brought(app: &mut App, name: &str, data: Option<String>, path: Option<String>) {
    let Some(w) = app.cmd.value_icons.as_mut() else {
        return;
    };
    let Some(r) = w.rows.get_mut(w.current) else {
        return;
    };
    r.bare();
    r.image = Some(name.to_string());
    w.files.retain(|f| f.name != name);
    w.files.push(File {
        name: name.to_string(),
        data,
        path,
    });
}

/// `visual.icons`'s answer: the window closes and the status bar says it; an error stays in the window.
pub fn answer(app: &mut App, r: Result<Value, String>) {
    let l = app.lang;
    match r {
        Ok(_) => {
            app.status = l.t("Icons of the values set", "Icônes des valeurs posées").into();
            app.cmd.value_icons = None;
        }
        Err(e) => {
            let e = crate::app::clip(&e, 600);
            app.status = crate::tr!(
                l,
                "Icons not set: {error}",
                "Icônes non posées : {error}",
                error = e
            );
            match app.cmd.value_icons.as_mut() {
                Some(w) => w.problem = Some(e),
                None => app.error = Some(e),
            }
        }
    }
}

/// Draws the open window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut w) = app.cmd.value_icons.take() else {
        return;
    };
    let l = app.lang;
    let (mut open, mut close) = (true, false);
    egui::Window::new(l.t("Icons of the values", "Icônes des valeurs"))
        .id(egui::Id::unique("bicraft-value-icons"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 620.0);
            widgets::dialog_body(ui, "bicraft-value-icons-body", |ui| body(app, ui, &mut w, l));
            if let Some(p) = &w.problem {
                ui.label(RichText::new(format!("⚠ {p}")).color(Tokens::of(app.prefs.theme).err_text));
            }
            let c = call(&w);
            let without = w.rows.iter().any(|r| r.rule.is_some() && r.chosen().is_none());
            let primary = widgets::Primary {
                label: l.t("Apply", "Appliquer"),
                enabled: c.is_some() && !without,
                why: if without {
                    l.t("A rule has no icon yet.", "Une règle n'a pas encore d'icône.")
                } else {
                    l.t("Nothing has changed.", "Rien n'a changé.")
                },
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
            if footer.ok()
                && let Some(c) = c
            {
                w.problem = None;
                app.run(c, Then::ValueIcons);
            }
            close |= footer.cancel.clicked();
        });
    if crate::keyboard::escape(ctx) {
        close = true;
    }
    let file = std::mem::take(&mut w.file);
    app.cmd.value_icons = (open && !close).then_some(w);
    if file {
        crate::rich::pick_image(app, crate::rich::ImageTarget::ValueIcon);
    }
}

/// The name of a line.
fn name_of(r: &Row, l: Lang) -> String {
    if let Some(rule) = &r.rule {
        let test = TESTS.iter().find(|t| t.0 == rule.test).unwrap_or(&TESTS[0]);
        let words = l.t(test.1, test.2);
        return match test.3 {
            0 => words.to_string(),
            1 => format!("{words} {}", rule.n),
            _ => crate::tr!(
                l,
                "Between {a} and {b}",
                "Entre {a} et {b}",
                a = rule.n,
                b = rule.to
            ),
        };
    }
    r.value
        .clone()
        .unwrap_or_else(|| l.t("All the others", "Toutes les autres").to_string())
}

fn body(app: &mut App, ui: &mut Ui, w: &mut Icons, l: Lang) {
    let t = Tokens::of(app.prefs.theme);
    if !crate::parts::ready(ui, l, bicraft_parts::ICONS) {
        return;
    }
    ui.horizontal(|ui| {
        let r = ui
            .button(l.t("Propose icons", "Proposer des icônes"))
            .on_hover_text(l.t(
                "Finds icons by the words of the values; nothing is put before Apply",
                "Trouve des icônes d'après les mots des valeurs ; rien n'est posé avant Appliquer",
            ));
        if r.clicked() {
            let n = propose(w);
            app.status = crate::trn!(
                l,
                n,
                ["{n} icon proposed", "{n} icons proposed"],
                ["{n} icône proposée", "{n} icônes proposées"]
            );
        }
        if ui.button(l.t("Remove all", "Tout retirer")).clicked() {
            w.rows.retain(|r| r.rule.is_none());
            w.rows.iter_mut().for_each(Row::bare);
            w.current = w.current.min(w.rows.len().saturating_sub(1));
        }
    });
    ui.add_space(4.0);
    let ink = format!("#{:02X}{:02X}{:02X}", t.text.r(), t.text.g(), t.text.b());
    let held = crate::pattern_ui::held(app);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(210.0);
            egui::ScrollArea::vertical()
                .id_salt("bicraft-value-icons-values")
                .max_height(300.0)
                .show(ui, |ui| {
                    widgets::page_keys(ui);
                    for i in 0..w.rows.len() {
                        let Some(r) = w.rows.get(i) else { break };
                        let name = name_of(r, l);
                        let icon = r.icon.as_deref().and_then(bicraft_lucide::get);
                        let first_rule = r.rule.is_some()
                            && i.checked_sub(1)
                                .and_then(|j| w.rows.get(j))
                                .is_none_or(|x| x.rule.is_none());
                        if first_rule {
                            ui.separator();
                            widgets::words(
                                ui,
                                l.t(
                                    "The first rule true of its figure",
                                    "La première règle vraie de son chiffre",
                                ),
                            );
                        }
                        let said = match r.image.as_ref().or(r.icon.as_ref()) {
                            Some(i) => {
                                crate::tr!(l, "{name}, icon {icon}", "{name}, icône {icon}", name, icon = i)
                            }
                            None => crate::tr!(l, "{name}, no icon", "{name}, sans icône", name),
                        };
                        let px = (SMALL * ui.ctx().pixels_per_point()).round().clamp(8.0, 128.0) as u32;
                        let hex = r.color.clone().unwrap_or_else(|| ink.clone());
                        let tex = match &r.image {
                            Some(n) => held
                                .iter()
                                .find(|h| h.name == *n)
                                .and_then(|h| crate::pattern_ui::small(ui.ctx(), h)),
                            None => icon.and_then(|i| thumbnail(ui.ctx(), i, &hex, px)),
                        };
                        let on = w.current == i;
                        let short: String = name.chars().take(26).collect();
                        let resp = ui
                            .horizontal(|ui| {
                                match tex {
                                    Some(t) => {
                                        ui.image((t.id(), vec2(SMALL, SMALL)));
                                    }
                                    None => {
                                        ui.allocate_space(vec2(SMALL, SMALL));
                                    }
                                }
                                ui.selectable_label(on, short)
                            })
                            .inner;
                        resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &said));
                        if resp.clicked() {
                            w.current = i;
                        }
                    }
                });
            let rules = w.rows.iter().filter(|r| r.rule.is_some()).count();
            if ui
                .add_enabled(
                    rules < MAX_RULES,
                    egui::Button::new(l.t("Add a rule by the figure", "Ajouter une règle par le chiffre")),
                )
                .clicked()
            {
                w.current = w.rows.len();
                w.rows.push(Row {
                    value: None,
                    icon: None,
                    image: None,
                    color: None,
                    rule: Some(Rule {
                        test: "under".into(),
                        n: 0.0,
                        to: 0.0,
                    }),
                });
            }
        });
        ui.vertical(|ui| {
            rule(ui, w, l);
            picker(app, ui, w, l, &t, &ink, &held);
        });
    });
}

/// What the rule chosen at the left asks, its place among the others, and the button that takes it away.
fn rule(ui: &mut Ui, w: &mut Icons, l: Lang) {
    let at = w.current;
    let Some(r) = w.rows.get_mut(at).and_then(|r| r.rule.as_mut()) else {
        return;
    };
    let (mut up, mut gone) = (false, false);
    ui.horizontal(|ui| {
        let name = ui.label(l.t("A figure", "Un chiffre")).id;
        let test = TESTS.iter().find(|t| t.0 == r.test).unwrap_or(&TESTS[0]);
        egui::ComboBox::from_id_salt("bicraft-value-icons-test")
            .selected_text(l.t(test.1, test.2))
            .show_ui(ui, |ui| {
                for (k, en, fr, _) in TESTS {
                    ui.selectable_value(&mut r.test, k.to_string(), l.t(en, fr));
                }
            })
            .response
            .labelled_by(name);
        for (i, n) in [&mut r.n, &mut r.to].into_iter().take(test.3).enumerate() {
            let name = match i {
                0 => name,
                _ => ui.label(l.t("and", "et")).id,
            };
            ui.add(egui::DragValue::new(n).speed(1.0)).labelled_by(name);
        }
        up = ui
            .small_button("⬆")
            .on_hover_text(l.t("Before the rule above", "Avant la règle du dessus"))
            .clicked();
        gone = ui.button(l.t("Remove the rule", "Retirer la règle")).clicked();
    });
    ui.add_space(4.0);
    let above = at
        .checked_sub(1)
        .filter(|i| w.rows.get(*i).is_some_and(|r| r.rule.is_some()));
    if let Some(above) = above.filter(|_| up) {
        w.rows.swap(at, above);
        w.current = above;
    }
    if gone {
        w.rows.remove(at);
        w.current = at.min(w.rows.len().saturating_sub(1));
    }
}

/// The icons to choose from for the line chosen at the left, the report's images, and the icon's colour.
fn picker(
    app: &mut App,
    ui: &mut Ui,
    w: &mut Icons,
    l: Lang,
    t: &Tokens,
    ink: &str,
    held: &[crate::pattern_ui::Held],
) {
    let label = ui.label(l.t("Search icons", "Rechercher des icônes"));
    let r = ui
        .add(
            crate::text_box::TextEdit::singleline(&mut w.query)
                .char_limit(200)
                .hint_text(l.t(
                    "English or French words: arrow, flèche, chart…",
                    "Mots en anglais ou en français : flèche, arrow, graphique…",
                ))
                .desired_width(370.0),
        )
        .labelled_by(label.id);
    if w.focus {
        r.request_focus();
        w.focus = false;
    }
    let sw = swatches(app);
    let Some(row) = w.rows.get_mut(w.current) else {
        return;
    };
    let hex = row.color.clone().unwrap_or_else(|| ink.to_string());
    let mut hits = bicraft_lucide::search(&w.query);
    if w.query.trim().is_empty() {
        // what its words propose comes first
        let first = row.value.as_deref().and_then(bicraft_lucide::propose);
        if let Some(i) = first.and_then(|f| hits.iter().position(|h| h.name == f.name)) {
            let x = hits.remove(i);
            hits.insert(0, x);
        }
    }
    egui::ScrollArea::vertical()
        .id_salt("bicraft-value-icons-grid")
        .max_height(190.0)
        .show(ui, |ui| {
            widgets::page_keys(ui);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
                for icon in hits.iter().take(MAX_SHOWN) {
                    let on = row.icon.as_deref() == Some(icon.name.as_str());
                    if tile(ui, icon, &hex, on).clicked() {
                        (row.icon, row.image) = (Some(icon.name.clone()), None);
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
    let mut file = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(l.t("Your images", "Vos images"));
        for h in held {
            let on = row.image.as_deref() == Some(h.name.as_str());
            let small = crate::pattern_ui::small(ui.ctx(), h);
            if crate::icon_gallery::picture_tile(ui, small.as_ref(), &h.name, on).clicked() {
                row.bare();
                row.image = Some(h.name.clone());
            }
        }
        file = ui.button(l.t("Choose a file…", "Choisir un fichier…")).clicked();
        if row.chosen().is_some() && ui.button(l.t("No icon", "Aucune icône")).clicked() {
            row.bare();
        }
    });
    w.file |= file;
    ui.add_space(4.0);
    // (an image keeps its own colours)
    if row.image.is_none() {
        colours(ui, row, &sw, l);
    }
    ui.label(
        RichText::new(l.t(
            "Icons from Lucide (lucide.dev), ISC licence.",
            "Icônes de Lucide (lucide.dev), licence ISC.",
        ))
        .color(t.text_dim),
    );
}

/// The colour of the icon of `row`.
fn colours(ui: &mut Ui, row: &mut Row, sw: &[(i64, String)], l: Lang) {
    ui.label(
        RichText::new(l.t("Color of this icon", "Couleur de cette icône")).font(crate::theme::bold(13.0)),
    );
    ui.horizontal_wrapped(|ui| {
        for (_, c) in sw {
            let name = crate::tr!(l, "Color {hex}", "Couleur {hex}", hex = c);
            let on = row.color.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(c));
            if swatch(ui, hex_color(c).unwrap_or(Color32::BLACK), &name, on).clicked() {
                row.color = Some(c.to_uppercase());
            }
        }
        if ui
            .selectable_label(
                row.color.is_none(),
                l.t("As the Format pane says", "Comme dit le volet Format"),
            )
            .clicked()
        {
            row.color = None;
        }
    });
}
