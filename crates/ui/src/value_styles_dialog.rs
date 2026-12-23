//! The Value styles dialog (docs/gaps.md G152, docs/formats/value-styles.md): reached from a
//! column's menu in the Data pane and the Model view, the Model tab's Value styles and the
//! palette. It lists the column's rules, in order (the first that holds wins), each a condition
//! whose editor depends on the column's type (a list of values, starts with, contains, an
//! interval with open or closed bounds, blank) and its colours (chart colour, cell background,
//! cell font colour) and its icon (a Lucide name, picked from the icons whose words start
//! with what is typed, and its colour); a fallback styles the other values. The preview shows the colours each
//! distinct value gets (`column.value_styles` with the rules being edited; a spread sample of a
//! long list). OK runs `column.set_value_styles`, with "Apply to report" and "Apply
//! automatically"; Remove styles removes them. The status bar (the polite live region) says what
//! was applied and skipped.
//!
//! Role: edit colour value (ui)

use std::collections::BTreeMap;

use egui::{CornerRadius, RichText, Sense, Stroke, Ui, vec2};
use serde_json::{Map, Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;
use crate::theme::{self, Tokens};
use crate::widgets;

pub const SET: &str = "column.set_value_styles";
pub const READ: &str = "column.value_styles";
/// Most rules the dialog edits.
const MAX_ROWS: usize = 200;
/// Values the preview asks for.
const PREVIEW: usize = 200;

/// A rule's condition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Equals,
    StartsWith,
    Contains,
    Range,
    Blank,
}

/// One rule as the dialog edits it.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub op: Op,
    /// `Equals`: one value per line; `StartsWith`, `Contains`: the text.
    pub text: String,
    pub low: String,
    pub low_inc: bool,
    pub high: String,
    pub high_inc: bool,
    pub ignore_case: bool,
    /// `#RRGGBB`, `theme:n`, or empty.
    pub color: String,
    pub background: String,
    pub font: String,
    /// A Lucide icon name (table cells), or empty.
    pub icon: String,
    /// The icon's colour, as `color` (empty: the rule's chart colour, else the foreground).
    pub icon_color: String,
    /// An image URL (https, or a PNG or SVG `data:` URL), or empty.
    pub image: String,
}

impl Default for Row {
    fn default() -> Self {
        Row {
            op: Op::Equals,
            text: String::new(),
            low: String::new(),
            low_inc: true,
            high: String::new(),
            high_inc: false,
            ignore_case: false,
            color: String::new(),
            background: String::new(),
            font: String::new(),
            icon: String::new(),
            icon_color: String::new(),
            image: String::new(),
        }
    }
}

/// What an answer is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The column's saved styles, when the dialog opens.
    Load,
    /// The preview of the rules being edited.
    Preview,
    /// OK or Remove styles.
    Save,
}

/// The open dialog.
#[derive(Debug, Clone, PartialEq)]
pub struct Dialog {
    pub table: String,
    pub column: String,
    /// `text`, `number`, `date`, `boolean` (empty until loaded).
    pub kind: String,
    pub rows: Vec<Row>,
    /// The fallback's colours (a row whose condition is unused).
    pub fallback: Row,
    pub use_fallback: bool,
    pub auto: bool,
    pub apply: bool,
    pub loaded: bool,
    /// The last preview: `{values, count, sampled}`.
    pub preview: Option<Value>,
    /// The styles last sent for a preview.
    pub previewed: Option<Value>,
    pub problem: Option<String>,
    /// Hex drafts of the colour pickers.
    pub drafts: BTreeMap<String, (String, String)>,
    /// The row (`None`: the fallback) whose image the file dialog is picking.
    pub picking: Option<Option<usize>>,
}

/// Opens the dialog on `table[column]` and reads its styles.
pub fn open(app: &mut App, table: &str, column: &str) {
    app.cmd.value_styles = Some(Dialog {
        table: table.to_string(),
        column: column.to_string(),
        kind: String::new(),
        rows: Vec::new(),
        fallback: Row::default(),
        use_fallback: false,
        auto: true,
        apply: true,
        loaded: false,
        preview: None,
        previewed: None,
        problem: None,
        drafts: BTreeMap::new(),
        picking: None,
    });
    app.run(
        Call {
            id: READ,
            params: json!({"table": table, "column": column, "limit": PREVIEW}),
        },
        Then::ValueStyles(Step::Load),
    );
}

/// `column.set_value_styles` without `styles` (a ribbon, menu or palette click) opens the dialog.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    if id != SET || params.get("styles").is_some() {
        return false;
    }
    let s = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    match (s("table"), s("column")) {
        (Some(t), Some(c)) => open(app, &t, &c),
        _ => {
            app.error = Some(format!(
                "✕ {}",
                app.lang.t(
                    "Select a column first (value styles colour the values of a column).",
                    "Sélectionnez d'abord une colonne (les styles des valeurs colorent les valeurs d'une colonne).",
                )
            ));
        }
    }
    true
}

fn color_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Object(o)) => o
            .get("theme")
            .and_then(Value::as_u64)
            .map_or_else(String::new, |n| format!("theme:{n}")),
        _ => String::new(),
    }
}

fn scalar_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn row_of(rule: &Value) -> Row {
    let w = rule.get("when").cloned().unwrap_or(Value::Null);
    let style = rule.get("style").cloned().unwrap_or(Value::Null);
    let mut r = Row {
        ignore_case: w.get("ignore_case").and_then(Value::as_bool).unwrap_or(false),
        color: color_text(style.get("color")),
        background: color_text(style.get("background")),
        font: color_text(style.get("font_color")),
        ..Row::default()
    };
    set_icon(&mut r, style.get("icon"));
    if let Some(u) = style.get("image").and_then(Value::as_str) {
        r.image = u.to_string();
    }
    if w.get("blank").is_some() {
        r.op = Op::Blank;
    } else if let Some(e) = w.get("equals") {
        r.op = Op::Equals;
        r.text = match e {
            Value::Array(a) => a.iter().map(scalar_text).collect::<Vec<_>>().join("\n"),
            one => scalar_text(one),
        };
    } else if let Some(t) = w.get("starts_with") {
        r.op = Op::StartsWith;
        r.text = scalar_text(t);
    } else if let Some(t) = w.get("contains") {
        r.op = Op::Contains;
        r.text = scalar_text(t);
    } else {
        r.op = Op::Range;
        for (k, inc, low) in [
            ("gt", false, true),
            ("gte", true, true),
            ("lt", false, false),
            ("lte", true, false),
        ] {
            if let Some(x) = w.get(k) {
                if low {
                    r.low = scalar_text(x);
                    r.low_inc = inc;
                } else {
                    r.high = scalar_text(x);
                    r.high_inc = inc;
                }
            }
        }
    }
    r
}

/// Keeps an answer of `column.value_styles` or `column.set_value_styles`.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    let Some(d) = app.cmd.value_styles.as_mut() else {
        return;
    };
    match (step, r) {
        (_, Err(e)) => d.problem = Some(crate::app::clip(&e, 400)),
        (Step::Load, Ok(v)) => {
            d.kind = v
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if let Some(st) = v.get("styles").filter(|s| s.is_object()) {
                d.rows = st
                    .get("rules")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .take(MAX_ROWS)
                    .map(row_of)
                    .collect();
                if let Some(f) = st.get("fallback") {
                    d.use_fallback = true;
                    d.fallback = row_of(&json!({"style": f}));
                }
                d.auto = st.get("auto").and_then(Value::as_bool).unwrap_or(true);
            }
            d.loaded = true;
            d.preview = Some(v);
            d.problem = None;
        }
        (Step::Preview, Ok(v)) => {
            d.preview = Some(v);
            d.problem = None;
        }
        (Step::Save, Ok(v)) => {
            let n = |k: &str| v.get(k).and_then(Value::as_array).map_or(0, Vec::len);
            app.status = crate::tr!(
                l,
                "Value styles saved: applied to {applied} visual(s), {skipped} skipped. Undo reverts it.",
                "Styles des valeurs enregistrés : appliqués à {applied} visuel(s), {skipped} ignoré(s). Annuler rétablit l'état d'avant.",
                applied = n("applied"),
                skipped = n("skipped")
            );
            app.cmd.value_styles = None;
        }
    }
}

/// A colour of a style as JSON (`None`: not set).
fn color_json(s: &str) -> Option<Value> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(n) = s.strip_prefix("theme:").and_then(|n| n.parse::<u64>().ok()) {
        return Some(json!({"theme": n}));
    }
    Some(json!(s))
}

fn style_json(r: &Row) -> Map<String, Value> {
    let mut o = Map::new();
    for (k, v) in [
        ("color", &r.color),
        ("background", &r.background),
        ("font_color", &r.font),
    ] {
        if let Some(c) = color_json(v) {
            o.insert(k.into(), c);
        }
    }
    let name = r.icon.trim();
    if !name.is_empty() {
        let mut i = Map::new();
        i.insert("name".into(), json!(name));
        if let Some(c) = color_json(&r.icon_color) {
            i.insert("color".into(), c);
        }
        o.insert("icon".into(), Value::Object(i));
    }
    let image = r.image.trim();
    if !image.is_empty() {
        o.insert("image".into(), json!(image));
    }
    o
}

/// A row's icon from a style's `icon` (a name, or `{name, color?}`).
fn set_icon(r: &mut Row, icon: Option<&Value>) {
    match icon {
        Some(Value::String(s)) => r.icon.clone_from(s),
        Some(Value::Object(o)) => {
            r.icon = o
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            r.icon_color = color_text(o.get("color"));
        }
        _ => {}
    }
}

/// A value typed for a column of `kind`.
fn typed(text: &str, kind: &str, l: Lang) -> Result<Value, String> {
    let t = text.trim();
    match kind {
        "number" => t
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|x| x.is_finite())
            .map(|x| json!(x))
            .ok_or_else(|| crate::tr!(l, "`{t}`: not a number", "`{t}` : pas un nombre", t)),
        "boolean" => match t.to_lowercase().as_str() {
            "true" | "vrai" => Ok(json!(true)),
            "false" | "faux" => Ok(json!(false)),
            _ => Err(crate::tr!(
                l,
                "`{t}`: not true or false",
                "`{t}` : ni vrai ni faux",
                t
            )),
        },
        _ => Ok(json!(t)),
    }
}

/// The `styles` the dialog's rules give, or what is wrong with them.
pub fn styles(d: &Dialog, l: Lang) -> Result<Value, String> {
    let mut rules = Vec::new();
    for (i, r) in d.rows.iter().enumerate() {
        let n = i + 1;
        let when = match r.op {
            Op::Blank => json!({"blank": true}),
            Op::Equals => {
                let values: Vec<Value> = r
                    .text
                    .lines()
                    .filter(|x| !x.trim().is_empty())
                    .map(|x| typed(x, &d.kind, l))
                    .collect::<Result<_, _>>()?;
                if values.is_empty() {
                    return Err(crate::tr!(
                        l,
                        "Rule {n}: type a value.",
                        "Règle {n} : saisissez une valeur.",
                        n
                    ));
                }
                let mut o = json!({"equals": values});
                if r.ignore_case {
                    o["ignore_case"] = json!(true);
                }
                o
            }
            Op::StartsWith | Op::Contains => {
                if r.text.is_empty() {
                    return Err(crate::tr!(
                        l,
                        "Rule {n}: type a text.",
                        "Règle {n} : saisissez un texte.",
                        n
                    ));
                }
                let key = if r.op == Op::StartsWith {
                    "starts_with"
                } else {
                    "contains"
                };
                let mut o = json!({ key: r.text });
                if r.ignore_case {
                    o["ignore_case"] = json!(true);
                }
                o
            }
            Op::Range => {
                let mut o = Map::new();
                if !r.low.trim().is_empty() {
                    o.insert(
                        if r.low_inc { "gte" } else { "gt" }.into(),
                        typed(&r.low, &d.kind, l)?,
                    );
                }
                if !r.high.trim().is_empty() {
                    o.insert(
                        if r.high_inc { "lte" } else { "lt" }.into(),
                        typed(&r.high, &d.kind, l)?,
                    );
                }
                if o.is_empty() {
                    return Err(crate::tr!(
                        l,
                        "Rule {n}: give a lower or an upper bound.",
                        "Règle {n} : donnez une borne basse ou haute.",
                        n
                    ));
                }
                Value::Object(o)
            }
        };
        let style = style_json(r);
        if style.is_empty() {
            return Err(crate::tr!(
                l,
                "Rule {n}: pick a colour.",
                "Règle {n} : choisissez une couleur.",
                n
            ));
        }
        rules.push(json!({"when": when, "style": style}));
    }
    let mut o = json!({"rules": rules, "auto": d.auto});
    if d.use_fallback {
        let f = style_json(&d.fallback);
        if !f.is_empty() {
            o["fallback"] = Value::Object(f);
        }
    }
    Ok(o)
}

/// The command OK runs.
pub fn call(d: &Dialog, l: Lang) -> Result<Call, String> {
    let st = styles(d, l)?;
    if d.rows.is_empty() && st.get("fallback").is_none() {
        return Err(l
            .t(
                "Add a rule, or use Remove styles.",
                "Ajoutez une règle, ou utilisez Supprimer les styles.",
            )
            .into());
    }
    Ok(Call {
        id: SET,
        params: json!({"table": d.table, "column": d.column, "styles": st, "apply": d.apply}),
    })
}

/// Draws the open dialog.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut d) = app.cmd.value_styles.clone() else {
        return;
    };
    let l = app.lang;
    let mut open = true;
    let mut close = false;
    egui::Window::new(l.t("Value styles", "Styles des valeurs"))
        .id(egui::Id::unique("bicraft-value-styles"))
        .collapsible(false)
        .resizable(true)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.set_width(760.0);
            widgets::dialog_body(ui, "bicraft-value-styles-body", |ui| body(app, ui, &mut d, l));
            footer(app, ui, &mut d, l, &mut close);
        });
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        close = true;
    }
    // an answer may have come while the clone was drawn: keep what it set
    if let Some(cur) = &app.cmd.value_styles {
        if !d.loaded && cur.loaded {
            d.kind.clone_from(&cur.kind);
            d.rows.clone_from(&cur.rows);
            d.fallback.clone_from(&cur.fallback);
            d.use_fallback = cur.use_fallback;
            d.auto = cur.auto;
            d.loaded = true;
        }
        if cur.preview != d.preview && cur.previewed == d.previewed {
            d.preview.clone_from(&cur.preview);
        }
        if cur.problem.is_some() && d.problem.is_none() {
            d.problem.clone_from(&cur.problem);
        }
    } else if !close {
        // saved: the answer closed the dialog
        return;
    }
    // a preview of the rules as they are now
    if d.loaded
        && let Ok(st) = styles(&d, l)
        && (!d.rows.is_empty() || st.get("fallback").is_some())
        && d.previewed.as_ref() != Some(&st)
    {
        d.previewed = Some(st.clone());
        let call = Call {
            id: READ,
            params: json!({"table": d.table, "column": d.column, "limit": PREVIEW, "styles": st}),
        };
        app.cmd.value_styles = Some(d.clone());
        app.run(call, Then::ValueStyles(Step::Preview));
    }
    app.cmd.value_styles = (open && !close).then_some(d);
}

fn labelled(ui: &mut Ui, label: &str, add: impl FnOnce(&mut Ui, egui::Id)) {
    ui.horizontal(|ui| {
        let r = ui.add_sized([150.0, 20.0], egui::Label::new(label));
        add(ui, r.id);
    });
}

fn op_text(op: Op, l: Lang) -> &'static str {
    match op {
        Op::Equals => l.t("is one of", "est l'une de"),
        Op::StartsWith => l.t("starts with", "commence par"),
        Op::Contains => l.t("contains", "contient"),
        Op::Range => l.t("is between", "est entre"),
        Op::Blank => l.t("is blank", "est vide"),
    }
}

fn ops(kind: &str) -> &'static [Op] {
    match kind {
        "text" => &[Op::Equals, Op::StartsWith, Op::Contains, Op::Blank],
        "number" | "date" => &[Op::Equals, Op::Range, Op::Blank],
        _ => &[Op::Equals, Op::Blank],
    }
}

/// The theme's data colours and the neutrals.
fn swatches(app: &App) -> Vec<String> {
    let mut out: Vec<String> = app
        .loaded
        .as_ref()
        .map(|l| bicraft_render::data_colors(&l.snap))
        .unwrap_or_default()
        .into_iter()
        .take(10)
        .collect();
    for n in ["#FFFFFF", "#F3F2F1", "#C8C6C4", "#605E5C", "#252423", "#000000"] {
        if !out.iter().any(|s| s.eq_ignore_ascii_case(n)) {
            out.push(n.to_string());
        }
    }
    out
}

/// A colour slot: the picker and a clear button.
fn color_slot(
    ui: &mut Ui,
    l: Lang,
    sw: &[String],
    drafts: &mut BTreeMap<String, (String, String)>,
    key: &str,
    value: &mut String,
    name: &str,
) {
    let cur = if value.starts_with('#') {
        json!(value)
    } else {
        Value::Null
    };
    if let Some(c) = crate::format_pane::pick_color(ui, l, sw, drafts, "value-styles", key, name, &cur, name)
    {
        *value = c;
    }
    if value.starts_with("theme:") {
        ui.label(RichText::new(value.as_str()).small());
    }
    if !value.is_empty() {
        let clear = crate::tr!(l, "{name}: clear", "{name} : effacer", name);
        let r = ui.small_button("×").on_hover_text(&clear);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &clear));
        if r.clicked() {
            value.clear();
        }
    }
}

/// Icon names offered under the icon box.
const ICON_SUGGESTIONS: usize = 6;

/// A rule's icon (table cells): the Lucide name typed, the icons whose words start with it
/// offered as buttons until one is chosen, and the icon's colour.
fn icon_slot(
    ui: &mut Ui,
    l: Lang,
    sw: &[String],
    drafts: &mut BTreeMap<String, (String, String)>,
    key: &str,
    row: &mut Row,
    prefix: &str,
) {
    let name = crate::tr!(l, "{prefix}: icon", "{prefix} : icône", prefix);
    ui.label(l.t("Icon", "Icône"));
    let r = ui.add(
        egui::TextEdit::singleline(&mut row.icon)
            .desired_width(110.0)
            .hint_text(l.t("Lucide name", "nom Lucide")),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &name));
    let typed = row.icon.trim().to_string();
    if !typed.is_empty()
        && crate::parts::ready(ui, l, bicraft_parts::ICONS)
        && bicraft_lucide::get(&typed).is_none()
    {
        for icon in bicraft_lucide::search(&typed).into_iter().take(ICON_SUGGESTIONS) {
            let pick = format!("{name}: {}", icon.name);
            let b = ui.small_button(icon.name.as_str()).on_hover_text(&pick);
            b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &pick));
            if b.clicked() {
                row.icon = icon.name.clone();
            }
        }
    }
    if !row.icon.trim().is_empty() {
        let cname = crate::tr!(
            l,
            "{prefix}: Icon colour",
            "{prefix} : Couleur de l'icône",
            prefix
        );
        ui.label(l.t("Icon colour", "Couleur de l'icône"));
        color_slot(ui, l, sw, drafts, key, &mut row.icon_color, &cname);
    }
}

/// A rule's image: its URL typed or pasted, and, where the shell has a file dialog, Choose file;
/// true when Choose file was clicked.
fn image_slot(ui: &mut Ui, l: Lang, row: &mut Row, prefix: &str, can_pick: bool) -> bool {
    let name = crate::tr!(l, "{prefix}: image URL", "{prefix} : URL de l'image", prefix);
    ui.label(l.t("Image", "Image"));
    let r = ui.add(
        egui::TextEdit::singleline(&mut row.image)
            .desired_width(140.0)
            .hint_text("https://… / data:image/png;base64,…"),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &name));
    if !can_pick {
        return false;
    }
    let choose = crate::tr!(
        l,
        "{prefix}: choose an image file",
        "{prefix} : choisir un fichier image",
        prefix
    );
    let b = ui
        .small_button(l.t("Choose file…", "Choisir un fichier…"))
        .on_hover_text(&choose);
    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &choose));
    b.clicked()
}

/// An image file as the `data:` URL a style keeps: a PNG as base64, an SVG as utf8 text with
/// `%`, `#` and double quotes percent-encoded (the forms Desktop 2.160 drew;
/// docs/formats/value-styles.md).
pub fn image_url(bytes: &[u8], l: Lang) -> Result<String, String> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok(format!("data:image/png;base64,{}", crate::rich::base64(bytes)));
    }
    if let Ok(text) = std::str::from_utf8(bytes)
        && text.contains("<svg")
    {
        let flat: String = text
            .split(['\n', '\r', '\t'])
            .map(str::trim)
            .collect::<Vec<_>>()
            .join(" ")
            .replace('%', "%25")
            .replace('#', "%23")
            .replace('"', "%22");
        return Ok(format!("data:image/svg+xml;utf8,{flat}"));
    }
    Err(l
        .t(
            "only PNG and SVG files can be used (the forms Power BI Desktop draws in a cell)",
            "seuls les fichiers PNG et SVG conviennent (les formes que Power BI Desktop dessine dans une cellule)",
        )
        .into())
}

/// Remove styles at the left, then OK and Cancel.
fn footer(app: &mut App, ui: &mut Ui, d: &mut Dialog, l: Lang, close: &mut bool) {
    if let Some(p) = &d.problem {
        let t = Tokens::of(app.prefs.theme);
        ui.label(RichText::new(format!("⚠ {p}")).color(t.warn));
    }
    let primary = widgets::Primary {
        label: l.t("OK", "OK"),
        enabled: d.loaded,
        why: l.t("Reading the column…", "Lecture de la colonne…"),
    };
    let loaded = d.loaded;
    let mut remove = false;
    let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |ui| {
        remove = ui
            .add_enabled(
                loaded,
                egui::Button::new(l.t("Remove styles", "Supprimer les styles")),
            )
            .on_hover_text(l.t(
                "Remove the column's value styles and the colours they wrote",
                "Supprimer les styles des valeurs de la colonne et les couleurs qu'ils ont écrites",
            ))
            .clicked();
    });
    if footer.ok() {
        match call(d, l) {
            Ok(c) => {
                d.problem = None;
                app.cmd.value_styles = Some(d.clone());
                app.run(c, Then::ValueStyles(Step::Save));
            }
            Err(e) => d.problem = Some(e),
        }
    }
    if remove {
        app.cmd.value_styles = Some(d.clone());
        app.run(
            Call {
                id: SET,
                params: json!({"table": d.table, "column": d.column, "styles": null}),
            },
            Then::ValueStyles(Step::Save),
        );
    }
    *close |= footer.cancel.clicked();
}

fn body(app: &mut App, ui: &mut Ui, d: &mut Dialog, l: Lang) {
    let t = Tokens::of(app.prefs.theme);
    let sw = swatches(app);
    labelled(ui, l.t("Column", "Colonne"), |ui, _| {
        ui.label(RichText::new(format!("{}[{}]", d.table, d.column)).font(theme::bold(13.0)));
    });
    if !d.loaded {
        ui.label(RichText::new(l.t("Reading the column…", "Lecture de la colonne…")).color(t.text_dim));
    }
    ui.label(
        RichText::new(l.t(
            "Rules apply in order: the first whose condition holds gives the value its colours. Chart colour colours charts; background and font colour colour table and matrix cells; an icon (a Lucide name) goes before the value in table cells.",
            "Les règles s'appliquent dans l'ordre : la première dont la condition est vraie donne ses couleurs à la valeur. La couleur de graphique colore les graphiques ; le fond et la couleur de police colorent les cellules des tables et des matrices ; une icône (un nom Lucide) précède la valeur dans les cellules des tables.",
        ))
        .color(t.text_dim),
    );
    ui.add_space(4.0);
    let kind = d.kind.clone();
    let mut remove: Option<usize> = None;
    let mut up: Option<usize> = None;
    let can_pick = app.shell.pick_image.is_some();
    // Choose file clicked: a rule's row, or the fallback (`None`)
    let mut choose: Option<Option<usize>> = None;
    egui::ScrollArea::vertical()
        .id_salt("bicraft-value-styles-rules")
        .max_height(280.0)
        .show(ui, |ui| {
            for (i, r) in d.rows.iter_mut().enumerate() {
                let n = i + 1;
                egui::Frame::new()
                    .stroke(Stroke::new(1.0, t.border))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(egui::Margin::same(4))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(crate::tr!(l, "Rule {n}", "Règle {n}", n))
                                    .font(theme::bold(13.0)),
                            );
                            let cond = crate::tr!(l, "Rule {n}: condition", "Règle {n} : condition", n);
                            egui::ComboBox::from_id_salt(("bicraft-vs-op", i))
                                .selected_text(op_text(r.op, l))
                                .width(130.0)
                                .show_ui(ui, |ui| {
                                    for op in ops(&kind) {
                                        ui.selectable_value(&mut r.op, *op, op_text(*op, l));
                                    }
                                })
                                .response
                                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &cond));
                            match r.op {
                                Op::Equals if kind == "boolean" => {
                                    let a = crate::tr!(l, "Rule {n}: value", "Règle {n} : valeur", n);
                                    let shown = if r.text.trim() == "false" {
                                        l.t("false", "faux")
                                    } else {
                                        l.t("true", "vrai")
                                    };
                                    egui::ComboBox::from_id_salt(("bicraft-vs-bool", i))
                                        .selected_text(shown)
                                        .show_ui(ui, |ui| {
                                            if ui
                                                .selectable_label(
                                                    r.text.trim() != "false",
                                                    l.t("true", "vrai"),
                                                )
                                                .clicked()
                                            {
                                                r.text = "true".into();
                                            }
                                            if ui
                                                .selectable_label(
                                                    r.text.trim() == "false",
                                                    l.t("false", "faux"),
                                                )
                                                .clicked()
                                            {
                                                r.text = "false".into();
                                            }
                                        })
                                        .response
                                        .widget_info(|| {
                                            egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &a)
                                        });
                                    if r.text.trim().is_empty() {
                                        r.text = "true".into();
                                    }
                                }
                                Op::Equals => {
                                    let a = crate::tr!(
                                        l,
                                        "Rule {n}: values, one per line",
                                        "Règle {n} : valeurs, une par ligne",
                                        n
                                    );
                                    let e = ui.add(
                                        egui::TextEdit::multiline(&mut r.text)
                                            .desired_rows(2)
                                            .desired_width(200.0)
                                            .hint_text(l.t("one value per line", "une valeur par ligne")),
                                    );
                                    e.widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, &a)
                                    });
                                }
                                Op::StartsWith | Op::Contains => {
                                    let a = crate::tr!(l, "Rule {n}: text", "Règle {n} : texte", n);
                                    let e =
                                        ui.add(egui::TextEdit::singleline(&mut r.text).desired_width(160.0));
                                    e.widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, &a)
                                    });
                                }
                                Op::Range => {
                                    let hint = if kind == "date" { "2024-01-31" } else { "0" };
                                    let ([from, to], end) = crate::i18n::around!(
                                        l,
                                        "{low} to {high}",
                                        "{low} à {high}",
                                        low,
                                        high
                                    );
                                    let lo = crate::tr!(l, "Rule {n}: from", "Règle {n} : de", n);
                                    widgets::words(ui, from);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut r.low)
                                            .desired_width(90.0)
                                            .hint_text(hint),
                                    )
                                    .widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, &lo)
                                    });
                                    ui.checkbox(&mut r.low_inc, l.t("included", "inclus"));
                                    let hi = crate::tr!(l, "Rule {n}: to", "Règle {n} : à", n);
                                    widgets::words(ui, to);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut r.high)
                                            .desired_width(90.0)
                                            .hint_text(hint),
                                    )
                                    .widget_info(|| {
                                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, &hi)
                                    });
                                    ui.checkbox(&mut r.high_inc, l.t("included", "inclus"));
                                    widgets::words(ui, end);
                                }
                                Op::Blank => {}
                            }
                            if matches!(r.op, Op::Equals | Op::StartsWith | Op::Contains) && kind == "text" {
                                let ic = crate::tr!(
                                    l,
                                    "Ignore case (rule {n})",
                                    "Ignorer la casse (règle {n})",
                                    n
                                );
                                ui.checkbox(&mut r.ignore_case, l.t("Ignore case", "Ignorer la casse"))
                                    .widget_info(|| {
                                        egui::WidgetInfo::selected(
                                            egui::Role::CheckBox,
                                            true,
                                            r.ignore_case,
                                            &ic,
                                        )
                                    });
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            for (slot, en, fr, value) in [
                                ("c", "Chart colour", "Couleur de graphique", &mut r.color),
                                ("b", "Background", "Fond", &mut r.background),
                                ("f", "Font colour", "Couleur de police", &mut r.font),
                            ] {
                                let name = crate::tr!(
                                    l,
                                    "Rule {n}: {what}",
                                    "Règle {n} : {what}",
                                    n,
                                    what = l.t(en, fr)
                                );
                                ui.label(l.t(en, fr));
                                color_slot(ui, l, &sw, &mut d.drafts, &format!("{i}{slot}"), value, &name);
                                ui.add_space(8.0);
                            }
                            let prefix = crate::tr!(l, "Rule {n}", "Règle {n}", n);
                            icon_slot(ui, l, &sw, &mut d.drafts, &format!("{i}i"), r, &prefix);
                            ui.add_space(8.0);
                            if image_slot(ui, l, r, &prefix, can_pick) {
                                choose = Some(Some(i));
                            }
                            ui.add_space(8.0);
                            let up_name = crate::tr!(l, "Rule {n}: move up", "Règle {n} : monter", n);
                            let ur = ui
                                .add_enabled(i > 0, egui::Button::new("↑"))
                                .on_hover_text(&up_name);
                            ur.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, i > 0, &up_name));
                            if ur.clicked() {
                                up = Some(i);
                            }
                            let rm = crate::tr!(l, "Rule {n}: remove", "Règle {n} : supprimer", n);
                            let rr = ui.button(l.t("Remove", "Supprimer")).on_hover_text(&rm);
                            rr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &rm));
                            if rr.clicked() {
                                remove = Some(i);
                            }
                        });
                    });
            }
        });
    if let Some(i) = remove
        && i < d.rows.len()
    {
        d.rows.remove(i);
    }
    if let Some(i) = up
        && i > 0
        && i < d.rows.len()
    {
        d.rows.swap(i, i - 1);
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                d.loaded && d.rows.len() < MAX_ROWS,
                egui::Button::new(l.t("Add rule", "Ajouter une règle")),
            )
            .clicked()
        {
            d.rows.push(Row::default());
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut d.use_fallback, l.t("Other values", "Autres valeurs"));
        if d.use_fallback {
            for (slot, en, fr) in [
                ("c", "Chart colour", "Couleur de graphique"),
                ("b", "Background", "Fond"),
                ("f", "Font colour", "Couleur de police"),
            ] {
                let name = crate::tr!(
                    l,
                    "Other values: {what}",
                    "Autres valeurs : {what}",
                    what = l.t(en, fr)
                );
                ui.label(l.t(en, fr));
                let value = match slot {
                    "c" => &mut d.fallback.color,
                    "b" => &mut d.fallback.background,
                    _ => &mut d.fallback.font,
                };
                color_slot(
                    ui,
                    l,
                    &sw,
                    &mut d.drafts,
                    &format!("fallback{slot}"),
                    value,
                    &name,
                );
            }
            let prefix = l.t("Other values", "Autres valeurs").to_string();
            icon_slot(ui, l, &sw, &mut d.drafts, "fallbacki", &mut d.fallback, &prefix);
            if image_slot(ui, l, &mut d.fallback, &prefix, can_pick) {
                choose = Some(None);
            }
        }
    });
    // Choose file: the shell's file dialog (one at a time), then the file as a data URL on the
    // frame it is picked
    if let Some(target) = choose
        && !app.dialog_open()
    {
        d.picking = Some(target);
    }
    let key = egui::Id::unique("value_styles.image");
    if let Some(target) = d.picking {
        let got = app.pick_image_at(key, choose.is_some());
        if got.is_some() || !app.asking(key) {
            d.picking = None;
        }
        match got {
            None => {}
            Some(Err(e)) => app.error = Some(format!("✕ {e}")),
            Some(Ok((name, bytes))) => match image_url(&bytes, l) {
                Ok(url) => {
                    let row = match target {
                        Some(i) => d.rows.get_mut(i),
                        None => Some(&mut d.fallback),
                    };
                    if let Some(r) = row {
                        r.image = url;
                    }
                }
                Err(e) => app.error = Some(format!("✕ {name}: {e}")),
            },
        }
    }
    ui.add_space(6.0);
    preview_ui(ui, d, l, &t);
    ui.add_space(6.0);
    ui.checkbox(&mut d.apply, l.t("Apply to report", "Appliquer au rapport"))
        .on_hover_text(l.t(
            "Write the colours into the visuals that show the column now",
            "Écrire les couleurs dans les visuels qui montrent la colonne maintenant",
        ));
    ui.checkbox(
        &mut d.auto,
        l.t("Apply automatically", "Appliquer automatiquement"),
    )
    .on_hover_text(l.t(
        "Apply the styles when they change and when a visual gets the column",
        "Appliquer les styles quand ils changent et quand un visuel reçoit la colonne",
    ));
}

fn swatch(ui: &mut Ui, hex: Option<&str>, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    match hex.and_then(crate::form::color) {
        Some(c) => {
            ui.painter().rect_filled(rect, CornerRadius::same(2), c);
        }
        None => {
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                CornerRadius::same(2),
                Stroke::new(1.0, t.border),
                egui::StrokeKind::Inside,
            );
        }
    }
}

fn preview_ui(ui: &mut Ui, d: &Dialog, l: Lang, t: &Tokens) {
    ui.label(RichText::new(l.t("Preview", "Aperçu")).font(theme::bold(13.0)));
    let Some(p) = &d.preview else {
        return;
    };
    let values = p
        .get("values")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if p.get("available") == Some(&Value::Bool(false)) {
        ui.label(
            RichText::new(l.t(
                "The column's values are not loaded.",
                "Les valeurs de la colonne ne sont pas chargées.",
            ))
            .color(t.text_dim),
        );
        return;
    }
    if p.get("sampled") == Some(&Value::Bool(true)) {
        let count = p.get("count").and_then(Value::as_u64).unwrap_or(0);
        ui.label(
            RichText::new(crate::tr!(
                l,
                "A sample of the column's {count} values.",
                "Un échantillon des {count} valeurs de la colonne.",
                count
            ))
            .color(t.text_dim),
        );
    }
    egui::ScrollArea::vertical()
        .id_salt("bicraft-value-styles-preview")
        .max_height(180.0)
        .show(ui, |ui| {
            egui::Grid::new("bicraft-value-styles-grid")
                .striped(true)
                .show(ui, |ui| {
                    ui.label(RichText::new(l.t("Value", "Valeur")).font(theme::bold(12.0)));
                    ui.label(RichText::new(l.t("Rule", "Règle")).font(theme::bold(12.0)));
                    ui.label(RichText::new(l.t("Chart", "Graphique")).font(theme::bold(12.0)));
                    ui.label(RichText::new(l.t("Cell", "Cellule")).font(theme::bold(12.0)));
                    ui.label(RichText::new(l.t("Icon, image", "Icône, image")).font(theme::bold(12.0)));
                    ui.end_row();
                    for v in &values {
                        let shown = crate::group_dialog::shown(v.get("value").unwrap_or(&Value::Null), l);
                        ui.label(crate::app::clip(&shown, 60));
                        let rule = match v.get("rule") {
                            Some(Value::Number(n)) => {
                                crate::tr!(l, "Rule {n}", "Règle {n}", n = n.as_u64().unwrap_or(0) + 1)
                            }
                            Some(Value::String(_)) => l.t("Other values", "Autres valeurs").to_string(),
                            _ => "—".into(),
                        };
                        ui.label(rule);
                        ui.horizontal(|ui| swatch(ui, v.get("color").and_then(Value::as_str), t));
                        ui.horizontal(|ui| {
                            let bg = v.get("background").and_then(Value::as_str);
                            let fg = v.get("font_color").and_then(Value::as_str);
                            let (rect, _) = ui.allocate_exact_size(vec2(60.0, 18.0), Sense::hover());
                            if let Some(c) = bg.and_then(crate::form::color) {
                                ui.painter().rect_filled(rect, CornerRadius::same(2), c);
                            }
                            let text_color = fg.and_then(crate::form::color).unwrap_or(t.text);
                            ui.painter().text(
                                rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "Abc",
                                egui::FontId::proportional(12.0),
                                text_color,
                            );
                        });
                        ui.horizontal(|ui| {
                            let icon = v.get("icon");
                            swatch(ui, icon.and_then(|i| i.get("color")).and_then(Value::as_str), t);
                            if let Some(n) = icon.and_then(|i| i.get("name")).and_then(Value::as_str) {
                                ui.label(n);
                            }
                            let kind = v.get("image").and_then(|i| i.get("kind")).and_then(Value::as_str);
                            if let Some(k) = kind {
                                ui.label(crate::tr!(l, "image ({k})", "image ({k})", k));
                            }
                        });
                        ui.end_row();
                    }
                });
        });
}
