//! Theme and formatting for the live-viewer snapshot (M8.2, `docs/dev/viewer.md`, "Formatting keys for the
//! renderer").
//!
//! Role: convert theme colour
//!
//! - [`resolve`]: the report's theme — built-in defaults for the base theme name (for a Fluent 2
//!   name, BIcraft's measured values of it, `theme_fluent2.rs`), overlaid with the
//!   base theme JSON found in the report resources (Desktop embeds it under
//!   `StaticResources/SharedResources/BaseThemes/`), overlaid with the custom theme JSON
//!   (`StaticResources/RegisteredResources/`).
//! - [`page_background`]: the page `background` object, else the theme's page style.
//! - [`visual_format`]: title, background, border, data labels and legend, from the theme's visual
//!   styles (`*` then the visual type) overlaid with the visual's `objects` /
//!   `visualContainerObjects`.
//!
//! The built-in palettes are the publicly documented default Power BI theme values; no theme file
//! is shipped.

use bicraft_report::{Page, Report, Resource, Visual};
use serde_json::{Map, Value, json};

#[path = "theme_fluent2.rs"]
mod fluent2;
#[path = "theme_format.rs"]
mod render_keys;
pub(crate) use render_keys::{series_format, totals_shown};

/// Largest theme document parsed (themes are tens of kilobytes; Desktop's base themes ~100 KB).
const MAX_THEME_BYTES: usize = 8 << 20;
/// Most data colors carried.
const MAX_DATA_COLORS: usize = 64;

/// The resolved report theme.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Theme {
    pub name: String,
    pub data_colors: Vec<String>,
    pub background: String,
    pub foreground: String,
    pub table_accent: String,
    pub font_family: String,
    pub font_size: f64,
    /// The sentiment and divergent colours (`good`, `neutral`, `bad`, `maximum`, `center`,
    /// `minimum`) the themes set.
    named: Map<String, Value>,
    /// `textClasses` of the base then the custom theme, merged per property.
    text_classes: Map<String, Value>,
    /// The structural colour classes ([`COLOR_CLASSES`]) the base theme file and the custom
    /// theme set (theme key → colour, the custom theme's winning): what Desktop colours its texts
    /// and grids with before a look's own defaults (docs/dev/render.md, "Theme colour classes").
    classes: Map<String, Value>,
    /// `visualStyles` of the base then the custom theme (later entries win).
    styles: Vec<Value>,
    /// Whether the last of `styles` is the custom theme's.
    custom_styles: bool,
    /// A custom theme without a base theme: Desktop keeps the classic look under it (light grey
    /// regular titles; Power BI Desktop 2.159.1231.0, 2026-11-24).
    classic: bool,
    /// A Fluent 2 base theme (`Fluent2-…`): the renderer draws the parts no theme property sets
    /// (table rows and rules, list slicer items) as Desktop drew that theme.
    pub(crate) fluent2: bool,
    /// The colour of a table's links (`hyperlink`), when a theme sets it.
    hyperlink: Option<String>,
}

/// The named colours [`Theme`] keeps (theme keys).
const NAMED_COLORS: [&str; 6] = ["good", "neutral", "bad", "maximum", "center", "minimum"];
/// The structural colour classes [`Theme::classes`] keeps: theme key → snapshot key.
const COLOR_CLASSES: [(&str, &str); 7] = [
    ("foreground", "foreground"),
    ("foregroundNeutralSecondary", "foreground_neutral_secondary"),
    ("foregroundNeutralTertiary", "foreground_neutral_tertiary"),
    ("background", "background"),
    ("backgroundLight", "background_light"),
    ("backgroundNeutral", "background_neutral"),
    ("tableAccent", "table_accent"),
];
/// The other name under which a theme file may set a colour class, in the public theme schema and in
/// Microsoft Learn's "Create custom report themes" (its table of structural colours).
const LEVEL_NAMES: [(&str, &str); 5] = [
    ("foreground", "firstLevelElements"),
    ("foregroundNeutralSecondary", "secondLevelElements"),
    ("backgroundLight", "thirdLevelElements"),
    ("foregroundNeutralTertiary", "fourthLevelElements"),
    ("backgroundNeutral", "secondaryBackground"),
];
/// Text classes the snapshot lists (those Customize theme edits).
const SNAPSHOT_TEXT_CLASSES: [&str; 4] = ["label", "title", "callout", "header"];
/// Text class properties the snapshot lists: theme key → snapshot key.
const TEXT_CLASS_PROPS: [(&str, &str); 4] = [
    ("fontFace", "font_face"),
    ("fontSize", "font_size"),
    ("color", "color"),
    ("fontWeight", "font_weight"),
];
/// Theme style objects the snapshot lists (those Customize theme edits): (visual type, object,
/// `$id` state).
const SNAPSHOT_STYLES: [(&str, &str, Option<&str>); 9] = [
    ("*", "background", None),
    ("*", "border", None),
    ("*", "visualHeader", None),
    ("*", "visualTooltip", None),
    ("page", "outspace", None),
    ("page", "background", None),
    ("page", "outspacePane", None),
    ("page", "filterCard", Some("Available")),
    ("page", "filterCard", Some("Applied")),
];

/// The default Power BI theme since 2020 (`CY20SU…` and later base themes).
const MODERN: [&str; 20] = [
    "#118DFF", "#12239E", "#E66C37", "#6B007B", "#E044A7", "#744EC2", "#D9B300", "#D64550", "#197278",
    "#1AAB40", "#15C6F4", "#4092FF", "#FFA058", "#BE5DC9", "#F472D0", "#B5A1FF", "#C4A200", "#FF8080",
    "#00DBBC", "#5BD667",
];

/// The classic Power BI theme (2018–2019 base themes).
const CLASSIC: [&str; 10] = [
    "#01B8AA", "#374649", "#FD625E", "#F2C80F", "#5F6B6D", "#8AD4EB", "#FE9666", "#A66999", "#3599B8",
    "#DFBFBF",
];

/// Built-in values for a base theme name (the default palette when the name is unknown).
fn builtin(name: &str) -> Theme {
    let lower = name.to_ascii_lowercase();
    let classic = lower.starts_with("cy18") || lower.starts_with("cy19") || lower.contains("classic");
    let (colors, foreground): (&[&str], &str) = if classic {
        (&CLASSIC, "#333333")
    } else {
        (&MODERN, "#252423")
    };
    Theme {
        name: name.to_string(),
        data_colors: colors.iter().map(|c| (*c).to_string()).collect(),
        background: "#FFFFFF".into(),
        foreground: foreground.into(),
        table_accent: colors.first().copied().unwrap_or("#118DFF").into(),
        font_family: "Segoe UI".into(),
        font_size: 10.0,
        named: Map::new(),
        text_classes: Map::new(),
        classes: Map::new(),
        styles: Vec::new(),
        custom_styles: false,
        classic: false,
        fluent2: false,
        hyperlink: None,
    }
}

/// `themeCollection.<key>.name`.
pub(crate) fn theme_ref<'a>(r: &'a Report, key: &str) -> Option<&'a str> {
    r.theme_collection
        .as_ref()?
        .get(key)?
        .get("name")?
        .as_str()
        .filter(|n| !n.is_empty())
}

/// The resource holding theme `name`: a file named `name` or `name.json`, preferring one under
/// `folder` (`SharedResources` / `RegisteredResources`).
fn find_resource<'a>(r: &'a Report, name: &str, folder: &str) -> Option<&'a Resource> {
    let wanted = name.to_ascii_lowercase();
    let with_json = format!("{wanted}.json");
    let matches = |res: &&Resource| {
        let file = res
            .path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&res.path)
            .to_ascii_lowercase();
        file == wanted || file == with_json
    };
    let folder = folder.to_ascii_lowercase();
    r.resources
        .iter()
        .filter(matches)
        .find(|res| res.path.to_ascii_lowercase().contains(&folder))
        .or_else(|| r.resources.iter().find(matches))
}

fn parse_theme(bytes: &[u8]) -> Option<Value> {
    if bytes.len() > MAX_THEME_BYTES {
        return None;
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let v: Value = serde_json::from_slice(bytes).ok()?;
    v.is_object().then_some(v)
}

fn color_text(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 64)
        .map(str::to_string)
}

/// The colour `doc` gives the class `key`, under either of its names.
fn class_color(doc: &Value, key: &str) -> Option<String> {
    let other = LEVEL_NAMES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, other)| *other);
    color_text(doc.get(key)).or_else(|| other.and_then(|o| color_text(doc.get(o))))
}

/// Overlays a theme document on `t`.
fn overlay(t: &mut Theme, doc: &Value) {
    if let Some(name) = doc.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) {
        t.name = name.to_string();
    }
    if let Some(colors) = doc.get("dataColors").and_then(Value::as_array) {
        let colors: Vec<String> = colors
            .iter()
            .filter_map(|c| color_text(Some(c)))
            .take(MAX_DATA_COLORS)
            .collect();
        if !colors.is_empty() {
            t.data_colors = colors;
        }
    }
    if let Some(c) = class_color(doc, "background") {
        t.background = c;
    }
    if let Some(c) = class_color(doc, "foreground") {
        t.foreground = c;
    }
    if let Some(c) = color_text(doc.get("tableAccent")) {
        t.table_accent = c;
    }
    if let Some(c) = color_text(doc.get("hyperlink")) {
        t.hyperlink = Some(c);
    }
    for key in NAMED_COLORS {
        if let Some(c) = color_text(doc.get(key)) {
            t.named.insert(key.into(), json!(c));
        }
    }
    if let Some(classes) = doc.get("textClasses").and_then(Value::as_object) {
        for class in SNAPSHOT_TEXT_CLASSES {
            let Some(props) = classes.get(class).and_then(Value::as_object) else {
                continue;
            };
            let merged = t
                .text_classes
                .entry(class.to_string())
                .or_insert_with(|| json!({}));
            if let Value::Object(m) = merged {
                for (key, out) in TEXT_CLASS_PROPS {
                    let v = match (key, props.get(key)) {
                        ("fontFace", Some(Value::String(s))) => first_font(s).map(Value::String),
                        ("fontSize", Some(Value::Number(n))) => n
                            .as_f64()
                            .filter(|s| s.is_finite() && *s > 0.0 && *s < 1000.0)
                            .map(number),
                        ("color", v) => color_text(v).map(Value::String),
                        ("fontWeight", Some(Value::String(s))) if s.len() <= 64 => Some(json!(s)),
                        _ => None,
                    };
                    if let Some(v) = v {
                        m.insert(out.into(), v);
                    }
                }
            }
        }
        t.text_classes
            .retain(|_, v| v.as_object().is_some_and(|m| !m.is_empty()));
    }
    let label = doc.get("textClasses").and_then(|c| c.get("label"));
    if let Some(face) = label
        .and_then(|l| l.get("fontFace"))
        .and_then(Value::as_str)
        .and_then(first_font)
    {
        t.font_family = face;
    }
    if let Some(size) = label
        .and_then(|l| l.get("fontSize"))
        .and_then(Value::as_f64)
        .filter(|s| s.is_finite() && *s > 0.0 && *s < 1000.0)
    {
        t.font_size = size;
    }
    if let Some(styles) = doc.get("visualStyles").filter(|s| s.is_object()) {
        t.styles.push(styles.clone());
    }
}

/// The theme `doc` alone gives a report: its own values over Power BI's defaults.
pub(crate) fn of_doc(doc: &Value) -> Theme {
    let mut t = builtin("default");
    overlay(&mut t, doc);
    for (key, _) in COLOR_CLASSES {
        if let Some(c) = class_color(doc, key) {
            t.classes.insert(key.into(), json!(c));
        }
    }
    t
}

/// A text colour of a theme ([`Theme::texts`]).
pub(crate) struct ThemeText {
    /// The theme property that sets it (`textClasses.title`).
    pub part: String,
    pub color: String,
    /// Its size in points and CSS weight, where the theme's text class gives them.
    pub size: Option<f64>,
    pub bold: bool,
}

impl Theme {
    /// The colours the theme writes text in: its foregrounds and its text classes.
    pub(crate) fn texts(&self) -> Vec<ThemeText> {
        let plain = |part: &str, color: String| ThemeText {
            part: part.into(),
            color,
            size: None,
            bold: false,
        };
        let mut out = vec![plain("foreground", self.foreground.clone())];
        for key in ["foregroundNeutralSecondary", "foregroundNeutralTertiary"] {
            if let Some(c) = color_text(self.classes.get(key)) {
                out.push(plain(key, c));
            }
        }
        if let Some(c) = &self.hyperlink {
            out.push(plain("hyperlink", c.clone()));
        }
        for (class, props) in &self.text_classes {
            let Some(color) = color_text(props.get("color")) else {
                continue;
            };
            let face = props.get("font_face").and_then(Value::as_str).unwrap_or_default();
            let weight = props
                .get("font_weight")
                .and_then(Value::as_str)
                .unwrap_or_default();
            out.push(ThemeText {
                part: format!("textClasses.{class}"),
                color,
                size: props.get("font_size").and_then(Value::as_f64),
                bold: face.to_ascii_lowercase().ends_with(" bold")
                    || weight.eq_ignore_ascii_case("bold")
                    || weight.parse::<u32>().is_ok_and(|w| w >= 700),
            });
        }
        out
    }

    /// The texts the theme's `visualStyles` colour and what they colour behind them: the part
    /// (`visualStyles.tableEx.*.columnHeaders.fontColor`), the text's colour and its background's, each as
    /// written. The background is the one set beside the text, else the one of the visual's style, else the one of
    /// every visual's, else the theme's. Text in a colour the style takes from the theme is that colour.
    pub(crate) fn styled_texts(&self) -> Vec<(String, String, String)> {
        let mut out: Vec<(String, String, String)> = Vec::new();
        let mut places: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        // (the custom theme's first, then the base's)
        let card_of = |kind: &str, look: &str| {
            self.styles
                .iter()
                .rev()
                .find_map(|s| card(s.get(kind)?.get(look)?))
        };
        let common = card_of("*", "*");
        for styles in &self.styles {
            for (kind, looks) in styles.as_object().into_iter().flatten() {
                for (look, objects) in looks.as_object().into_iter().flatten() {
                    let behind = card_of(kind, look)
                        .or_else(|| common.clone())
                        .unwrap_or_else(|| self.background.clone());
                    for (object, entries) in objects.as_object().into_iter().flatten() {
                        for entry in entries
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_object)
                        {
                            for (key, v) in entry {
                                let Some(beside) = text_color_key(key) else {
                                    continue;
                                };
                                let Some(color) = self.style_color(v) else {
                                    continue;
                                };
                                let near = beside
                                    .iter()
                                    .find_map(|k| self.style_color(entry.get(k.as_str())?))
                                    .filter(|_| is_shown(entry))
                                    .or_else(|| self.style_color(&filled(objects, object, entry)?));
                                // (`$id`: one of the object's states, a button under the pointer)
                                let state = entry.get("$id").and_then(Value::as_str);
                                let state = state.map(|s| format!("[{s}]")).unwrap_or_default();
                                let part = format!("visualStyles.{kind}.{look}.{object}{state}.{key}");
                                let text = (part.clone(), color, near.unwrap_or_else(|| behind.clone()));
                                // a later theme's value replaces the one before it
                                match places.get(&part).and_then(|i| out.get_mut(*i)) {
                                    Some(before) => *before = text,
                                    None => {
                                        places.insert(part, out.len());
                                        out.push(text);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// A colour of a style, which may be one of the theme's own.
    fn style_color(&self, v: &Value) -> Option<String> {
        v.pointer("/solid/color")?;
        color(v, Some(self))
    }

    /// The colours the theme fills marks with: its data colours, the table accent, and the
    /// sentiment and divergent colours it sets.
    pub(crate) fn marks(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .data_colors
            .iter()
            .enumerate()
            .map(|(i, c)| (format!("dataColors[{i}]"), c.clone()))
            .collect();
        out.push(("tableAccent".into(), self.table_accent.clone()));
        for key in NAMED_COLORS {
            if let Some(c) = color_text(self.named.get(key)) {
                out.push((key.into(), c));
            }
        }
        out
    }
}

/// Whether an entry of a style is shown and opaque, so that its background is what lies behind.
fn is_shown(entry: &Map<String, Value>) -> bool {
    entry.get("show").and_then(Value::as_bool) != Some(false)
        && entry.get("transparency").and_then(Value::as_f64).unwrap_or(0.0) < 50.0
}

/// The colour of the card behind a visual that a style gives it.
fn card(objects: &Value) -> Option<String> {
    let entry = objects.get("background")?.get(0)?.as_object()?;
    let color = entry.get("color")?.pointer("/solid/color");
    color_text(color).filter(|_| is_shown(entry))
}

/// The colour a button or a shape is filled with behind its `text`, in the state of `entry` (`$id`), else in the
/// one it has at rest.
fn filled(objects: &Value, object: &str, entry: &Map<String, Value>) -> Option<Value> {
    if object != "text" {
        return None;
    }
    let fills = objects.get("fill")?.as_array()?;
    let shown = |f: &&Value| f.as_object().is_some_and(is_shown) && f.get("fillColor").is_some();
    let same = fills
        .iter()
        .filter(shown)
        .find(|f| f.get("$id") == entry.get("$id"));
    same.or_else(|| fills.iter().find(shown))?
        .get("fillColor")
        .cloned()
}

/// For a property that colours a text, the properties of the same entry that colour what is behind it.
fn text_color_key(key: &str) -> Option<Vec<String>> {
    for (ends, behind) in [
        ("fontColor", ["backColor", "background"]),
        ("fontColorPrimary", ["backColorPrimary", "backColor"]),
        ("fontColorSecondary", ["backColorSecondary", "backColor"]),
        ("labelColor", ["backgroundColor", "labelBackgroundColor"]),
        ("titleColor", ["backgroundColor", "background"]),
    ] {
        if key == ends {
            return Some(behind.iter().map(ToString::to_string).collect());
        }
    }
    None
}

/// The first family of a CSS font list (`'Segoe UI', wf_segoe-ui_normal, …` → `Segoe UI`).
fn first_font(list: &str) -> Option<String> {
    let first = list.split(',').next()?.trim().trim_matches(['\'', '"']).trim();
    (!first.is_empty() && first.len() <= 128).then(|| first.to_string())
}

/// The fallback list Power BI Desktop gives a Segoe UI face (`Segoe UI Bold` → `'Segoe UI Bold',
/// wf_segoe-ui_bold, helvetica, arial, sans-serif`), for a bare face name written into a visual's
/// objects or a theme; any other text (a list already, another family) is kept. Desktop
/// 2.160.1151.0 draws a bare `Segoe UI Bold` in its fallback serif face, since `Segoe UI Bold` is
/// no font family name (docs/formats/pbir.md, "Font families").
pub(crate) fn font_family_list(family: &str) -> Option<String> {
    let alias = match family.trim().to_ascii_lowercase().as_str() {
        "segoe ui" => "wf_segoe-ui_normal",
        "segoe ui light" => "wf_segoe-ui_light",
        "segoe ui semilight" => "wf_segoe-ui_semilight",
        "segoe ui semibold" => "wf_segoe-ui_semibold",
        "segoe ui bold" => "wf_segoe-ui_bold",
        _ => return None,
    };
    Some(format!(
        "'{}', {alias}, helvetica, arial, sans-serif",
        family.trim()
    ))
}

/// Whether a formatting property names a font family (`fontFamily`, `titleFontFamily`…).
pub(crate) fn is_font_family_property(name: &str) -> bool {
    name == "fontFamily" || name.ends_with("FontFamily")
}

/// The report's resolved theme; `None` when the report names no theme.
pub(crate) fn resolve(r: &Report) -> Option<Theme> {
    let base = theme_ref(r, "baseTheme");
    let custom = theme_ref(r, "customTheme");
    if base.is_none() && custom.is_none() {
        return None;
    }
    let base_doc = base
        .and_then(|b| find_resource(r, b, "SharedResources"))
        .and_then(|res| parse_theme(&res.bytes));
    let custom_doc = custom
        .and_then(|c| find_resource(r, c, "RegisteredResources"))
        .and_then(|res| parse_theme(&res.bytes));
    let mut t = builtin(base.unwrap_or("default"));
    t.classic = base.is_none();
    for doc in base_doc.iter().chain(&custom_doc) {
        for (key, _) in COLOR_CLASSES {
            if let Some(c) = class_color(doc, key) {
                t.classes.insert(key.into(), json!(c));
            }
        }
    }
    // a Fluent 2 base theme without its file: BIcraft's measured look of it (theme_fluent2.rs),
    // its texts and grids in the colour classes the theme files set, under the files
    if base.is_some_and(fluent2::is_fluent2) {
        let title = [&custom_doc, &base_doc]
            .into_iter()
            .flatten()
            .find_map(|d| color_text(d.pointer("/textClasses/title/color")));
        let doc = fluent2::doc(&t.classes, title.as_deref());
        overlay(&mut t, &doc);
        t.fluent2 = true;
    }
    for doc in base_doc.iter().chain(&custom_doc) {
        overlay(&mut t, doc);
    }
    t.custom_styles = custom_doc
        .as_ref()
        .is_some_and(|d| d.get("visualStyles").is_some_and(Value::is_object));
    Some(t)
}

pub(crate) fn theme_json(t: Option<&Theme>) -> Value {
    let Some(t) = t else {
        return Value::Null;
    };
    let mut o = Map::new();
    o.insert("name".into(), json!(t.name));
    o.insert("data_colors".into(), json!(t.data_colors));
    o.insert("background".into(), json!(t.background));
    o.insert("foreground".into(), json!(t.foreground));
    o.insert("table_accent".into(), json!(t.table_accent));
    o.insert("font_family".into(), json!(t.font_family));
    o.insert("font_size".into(), number(t.font_size));
    if t.classic {
        o.insert("classic".into(), Value::Bool(true));
    }
    if t.fluent2 {
        o.insert("fluent2".into(), Value::Bool(true));
    }
    for (k, v) in &t.named {
        o.insert(k.clone(), v.clone());
    }
    if !t.text_classes.is_empty() {
        o.insert("text_classes".into(), Value::Object(t.text_classes.clone()));
    }
    let classes: Map<String, Value> = COLOR_CLASSES
        .iter()
        .filter_map(|(key, out)| Some(((*out).to_string(), t.classes.get(*key)?.clone())))
        .collect();
    if !classes.is_empty() {
        o.insert("color_classes".into(), Value::Object(classes));
    }
    let styles = style_defaults(t);
    if !styles.is_empty() {
        o.insert("styles".into(), Value::Object(styles));
    }
    Value::Object(o)
}

/// The theme's values of the style objects Customize theme edits ([`SNAPSHOT_STYLES`]): visual
/// type → object (`object.State` for a `$id` entry) → property → plain value, base then custom
/// theme, later entries winning; a state's entry starts from the stateless ones.
fn style_defaults(t: &Theme) -> Map<String, Value> {
    let mut out = Map::new();
    for (vt, object, state) in SNAPSHOT_STYLES {
        // the Filters pane objects sit under `page` in the public schema, under `*` in Microsoft
        // Learn's example (as `theme_object_entries` reads them)
        let keys: &[&str] = if matches!(object, "outspacePane" | "filterCard") {
            &["*", "page"]
        } else {
            &[vt]
        };
        let mut entries: Vec<&Value> = Vec::new();
        for styles in &t.styles {
            for key in keys {
                if let Some(list) = styles
                    .get(*key)
                    .and_then(|s| s.get("*"))
                    .and_then(|s| s.get(object))
                    .and_then(Value::as_array)
                {
                    entries.extend(list.iter().take(64).filter(|e| e.is_object()));
                }
            }
        }
        let id = |e: &Value| e.get("$id").and_then(Value::as_str).map(str::to_string);
        let mut ordered: Vec<&Value> = entries.iter().copied().filter(|e| id(e).is_none()).collect();
        if let Some(st) = state {
            ordered.extend(
                entries
                    .iter()
                    .copied()
                    .filter(|e| id(e).is_some_and(|x| x.eq_ignore_ascii_case(st))),
            );
        }
        let mut props = Map::new();
        for e in ordered {
            let Some(m) = e.as_object() else { continue };
            for name in m.keys().filter(|k| *k != "$id").take(64) {
                if let Some(v) = entry_value(e, name, true, Some(t)) {
                    props.insert(name.clone(), v);
                }
            }
        }
        if props.is_empty() {
            continue;
        }
        let key = match state {
            Some(st) => format!("{object}.{st}"),
            None => object.to_string(),
        };
        if let Value::Object(by_type) = out.entry(vt.to_string()).or_insert_with(|| json!({})) {
            by_type.insert(key, Value::Object(props));
        }
    }
    out
}

/// A float as a JSON number, integral values without a fraction.
pub(crate) fn number(x: f64) -> Value {
    if x.is_finite() && x.fract() == 0.0 && x.abs() < 9.0e15 {
        json!(x as i64)
    } else if x.is_finite() {
        json!(x)
    } else {
        Value::Null
    }
}

// ---------------------------------------------------------------------------------------------
// property values
// ---------------------------------------------------------------------------------------------

/// A property value, from a visual (`{"expr": {"Literal": {"Value": "14D"}}}`) or a theme style
/// (plain JSON).
#[derive(Debug, Clone, PartialEq)]
enum Prop {
    Bool(bool),
    Num(f64),
    Text(String),
    Color(String),
}

/// A PBIR literal (`true`, `14D`, `12L`, `'left'`, `datetime'…'`).
fn literal(text: &str) -> Option<Prop> {
    let t = text.trim();
    match t {
        "true" => return Some(Prop::Bool(true)),
        "false" => return Some(Prop::Bool(false)),
        _ => {}
    }
    if let Some(inner) = t.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return Some(Prop::Text(inner.replace("''", "'")));
    }
    // a date (a continuous date axis' `start` / `end`): its ISO text
    if let Some(inner) = t.strip_prefix("datetime'").and_then(|s| s.strip_suffix('\'')) {
        return Some(Prop::Text(inner.to_string()));
    }
    let digits = t.strip_suffix(['D', 'L', 'M']).unwrap_or(t);
    digits
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
        .map(Prop::Num)
}

/// Resolves a color value: a literal, a theme data color, or a theme style string.
pub(crate) fn color(v: &Value, theme: Option<&Theme>) -> Option<String> {
    let c = v.get("solid").and_then(|s| s.get("color")).unwrap_or(v);
    if let Some(s) = c.as_str() {
        return Some(s.to_string());
    }
    let expr = c.get("expr")?;
    if let Some(Prop::Text(s)) = expr
        .get("Literal")
        .and_then(|l| l.get("Value"))
        .and_then(Value::as_str)
        .and_then(literal)
    {
        return Some(s);
    }
    let tdc = expr.get("ThemeDataColor")?;
    let id = tdc.get("ColorId").and_then(Value::as_i64)?;
    let percent = tdc.get("Percent").and_then(Value::as_f64).unwrap_or(0.0);
    // a report that names no theme: Power BI Desktop 2.160.1151.0's swatches for it are white,
    // black (`ColorId` 0 and 1) and the classic data colours (#01B8AA, #374649, #FD625E…), and
    // their picks are saved as those ids (seen 2026-12-02)
    let mut fallback = builtin("classic");
    fallback.foreground = "#000000".into();
    let t = theme.unwrap_or(&fallback);
    let base = match id {
        0 => t.background.clone(),
        1 => t.foreground.clone(),
        n => usize::try_from(n)
            .ok()
            .and_then(|n| n.checked_sub(2))
            .and_then(|i| t.data_colors.get(i))
            .cloned()?,
    };
    Some(shade(&base, percent))
}

/// The colour of the theme swatch `id` (a `ThemeDataColor` `ColorId`: 0 the background, 1 the
/// foreground, 2 and up the data colours) under report `r`'s theme, as Desktop's swatches show it.
pub(crate) fn swatch(r: &Report, id: i64) -> Option<String> {
    let theme = resolve(r);
    color(
        &json!({"expr": {"ThemeDataColor": {"ColorId": id, "Percent": 0}}}),
        theme.as_ref(),
    )
}

/// `v`, one of BIcraft's visuals `b`, with the settings Power BI Desktop gives it from the report's theme: each property
/// its capabilities declare that the theme's general styles or those of its type set, where the visual sets nothing
/// itself (docs/formats/visual-identity.md "Over the base theme"). `None` when the theme gives it nothing. The
/// identity's own objects are read from the theme by [`crate::identity::of_visual`]; a size comes as a text, which our
/// visuals leave aside.
pub(crate) fn with_styles(
    v: &Visual,
    b: &crate::builtin_visuals::BuiltinVisual,
    theme: Option<&Theme>,
) -> Option<Visual> {
    let t = theme?;
    let declared = b.objects()?;
    let base = t.styles.first().filter(|_| t.fluent2).map(fluent2::passed);
    let styles = base.iter().chain(t.styles.iter().skip(usize::from(t.fluent2)));
    let mut given: Map<String, Value> = Map::new();
    for styles in styles {
        for key in ["*", b.guid] {
            let of_type = styles
                .get(key)
                .and_then(|s| s.get("*"))
                .and_then(Value::as_object);
            for (object, entries) in of_type.into_iter().flatten().take(500) {
                let Some(known) = declared.get(object).and_then(|o| o.get("properties")) else {
                    continue;
                };
                if crate::identity::is_own_object(object) {
                    continue;
                }
                let Some(entry) = entries.get(0) else { continue };
                for (name, _) in entry.as_object().into_iter().flatten().take(200) {
                    if known.get(name).is_none() || name.to_ascii_lowercase().ends_with("fontsize") {
                        continue;
                    }
                    let lit = match prop(entry, name, true, theme) {
                        Some(Prop::Bool(x)) => crate::rich::bool_lit(x),
                        Some(Prop::Num(x)) => crate::rich::num_lit(x),
                        Some(Prop::Text(x)) => crate::rich::text_lit(&x),
                        Some(Prop::Color(c)) => crate::rich::color_lit(&c),
                        None => continue,
                    };
                    let props = given.entry(object.clone()).or_insert_with(|| json!({}));
                    if let Some(props) = props.as_object_mut() {
                        props.insert(name.clone(), lit);
                    }
                }
            }
        }
    }
    if given.is_empty() {
        return None;
    }
    let mut out = v.clone();
    for (object, props) in &given {
        // (an object that is not written as one is left as it is)
        let Ok(list) = crate::rich::object_list(&mut out, "objects", object) else {
            continue;
        };
        let Ok(own) = crate::rich::plain_props(list) else {
            continue;
        };
        for (name, lit) in props.as_object().into_iter().flatten() {
            if !own.contains_key(name) {
                own.insert(name.clone(), lit.clone());
            }
        }
    }
    Some(out)
}

/// `objects` with each theme colour (`{"expr": {"ThemeDataColor": …}}`, as Power BI Desktop saves
/// a colour picked from the theme's swatches) replaced by its `'#RRGGBB'` literal under `theme`,
/// for readers that take literals only (BIcraft's own visuals); `None` when it holds none.
pub(crate) fn literal_theme_colors(objects: &Value, theme: Option<&Theme>) -> Option<Value> {
    fn walk(v: &mut Value, theme: Option<&Theme>, depth: usize, changed: &mut bool) {
        if depth > 32 {
            return;
        }
        match v {
            Value::Object(o) => {
                let tdc = o.get("expr").is_some_and(|e| e.get("ThemeDataColor").is_some());
                if tdc {
                    if let Some(c) = color(&Value::Object(o.clone()), theme) {
                        *v = json!({"expr": {"Literal": {"Value": format!("'{c}'")}}});
                        *changed = true;
                    }
                    return;
                }
                for x in o.values_mut() {
                    walk(x, theme, depth + 1, changed);
                }
            }
            Value::Array(a) => {
                for x in a.iter_mut().take(10_000) {
                    walk(x, theme, depth + 1, changed);
                }
            }
            _ => {}
        }
    }
    fn has(v: &Value, depth: usize) -> bool {
        depth <= 32
            && match v {
                Value::Object(o) => o.contains_key("ThemeDataColor") || o.values().any(|x| has(x, depth + 1)),
                Value::Array(a) => a.iter().take(10_000).any(|x| has(x, depth + 1)),
                _ => false,
            }
    }
    if !has(objects, 0) {
        return None;
    }
    let mut out = objects.clone();
    let mut changed = false;
    walk(&mut out, theme, 0, &mut changed);
    changed.then_some(out)
}

/// Lightens (`percent` > 0) or darkens (< 0) a `#RRGGBB` color; other spellings pass through.
fn shade(hex: &str, percent: f64) -> String {
    let parsed = hex
        .strip_prefix('#')
        .filter(|h| h.len() == 6)
        .and_then(|h| u32::from_str_radix(h, 16).ok());
    let Some(rgb) = parsed else {
        return hex.to_string();
    };
    if percent == 0.0 || !percent.is_finite() {
        return hex.to_uppercase();
    }
    let p = percent.clamp(-1.0, 1.0);
    let channel = |shift: u32| {
        let c = f64::from((rgb >> shift) & 0xFF);
        let v = if p > 0.0 {
            c + (255.0 - c) * p
        } else {
            c * (1.0 + p)
        };
        v.round().clamp(0.0, 255.0) as u32
    };
    format!("#{:02X}{:02X}{:02X}", channel(16), channel(8), channel(0))
}

/// One property of a visual object entry (`properties.<name>.expr.Literal.Value`) or of a theme
/// style entry (`<name>`), colors resolved.
fn prop(entry: &Value, name: &str, from_theme: bool, theme: Option<&Theme>) -> Option<Prop> {
    let v = if from_theme {
        entry.get(name)?
    } else {
        entry.get("properties")?.get(name)?
    };
    if v.get("solid").is_some() {
        return color(v, theme).map(Prop::Color);
    }
    if from_theme {
        return match v {
            Value::Bool(b) => Some(Prop::Bool(*b)),
            Value::Number(n) => n.as_f64().map(Prop::Num),
            Value::String(s) => Some(Prop::Text(s.clone())),
            _ => None,
        };
    }
    let expr = v.get("expr")?;
    if expr.get("ThemeDataColor").is_some() {
        return color(v, theme).map(Prop::Color);
    }
    expr.get("Literal")?.get("Value")?.as_str().and_then(literal)
}

fn prop_json(p: &Prop) -> Value {
    match p {
        Prop::Bool(b) => json!(b),
        Prop::Num(x) => number(*x),
        Prop::Text(s) | Prop::Color(s) => json!(s),
    }
}

/// Style sources for one visual, lowest priority first: (entry, is theme style).
fn sources<'a>(v: &'a Visual, theme: Option<&'a Theme>, object: &str) -> Vec<(&'a Value, bool)> {
    let mut out = Vec::new();
    if let Some(t) = theme {
        let ty = v.visual_type.as_deref().unwrap_or("");
        for styles in &t.styles {
            for key in ["*", ty] {
                if key.is_empty() {
                    continue;
                }
                if let Some(entry) = styles
                    .get(key)
                    .and_then(|s| s.get("*"))
                    .and_then(|s| s.get(object))
                    .and_then(|o| o.get(0))
                {
                    out.push((entry, true));
                }
            }
        }
    }
    for key in ["objects", "visualContainerObjects"] {
        if let Some(entry) = v
            .visual_extra
            .get(key)
            .and_then(|o| o.get(object))
            .and_then(|o| o.get(0))
        {
            out.push((entry, false));
        }
    }
    out
}

/// What the theme's styles say of `object` on the visuals of type `ty` in each button state (`$id`: `default`
/// where there is none), in the form a visual's own file says it (`{selector: {id}, properties}`).
pub(crate) fn state_styles(ty: &str, theme: Option<&Theme>, object: &str) -> Vec<Value> {
    let quoted = |t: &str| json!({"expr": {"Literal": {"Value": format!("'{}'", t.replace('\'', "''"))}}});
    let literal = |t: String| json!({"expr": {"Literal": {"Value": t}}});
    let mut states: Map<String, Value> = Map::new();
    let of_type = |styles: &Value| {
        let mut types = styles.as_object()?.iter();
        let found = types.find(|(k, _)| k.eq_ignore_ascii_case(ty))?.1;
        found.get("*")?.get(object)?.as_array().cloned()
    };
    for entry in theme
        .into_iter()
        .flat_map(|t| &t.styles)
        .filter_map(of_type)
        .flatten()
        .take(64)
    {
        let Some(props) = entry.as_object() else { continue };
        let id = props.get("$id").and_then(Value::as_str).unwrap_or("default");
        let Some(held) = states
            .entry(id.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
        else {
            continue;
        };
        for (name, _) in props.iter().filter(|(k, _)| *k != "$id").take(64) {
            let value = match prop(&entry, name, true, theme) {
                Some(Prop::Bool(b)) => literal(b.to_string()),
                Some(Prop::Num(x)) => literal(format!("{x}D")),
                Some(Prop::Text(t)) => quoted(&t),
                Some(Prop::Color(c)) => json!({"solid": {"color": quoted(&c)}}),
                None => continue,
            };
            held.insert(name.clone(), value);
        }
    }
    states
        .into_iter()
        .map(|(id, properties)| json!({"selector": {"id": id}, "properties": properties}))
        .collect()
}

/// `(output key, property names)`: the first property name that is set wins.
type PropMap<'a> = (&'a str, &'a [&'a str]);

/// Collects `(output key, property names)` of one object into a JSON map (later sources win).
fn object_json(v: &Visual, theme: Option<&Theme>, object: &str, props: &[(&str, &[&str])]) -> Option<Value> {
    let mut o = Map::new();
    for (entry, from_theme) in sources(v, theme, object) {
        for (key, names) in props {
            for name in *names {
                if let Some(p) = prop(entry, name, from_theme, theme) {
                    let value = match (*key, &p) {
                        // alignment, legend position and divider style are lower-case in the snapshot
                        ("alignment" | "position" | "style", Prop::Text(s)) => {
                            json!(s.to_ascii_lowercase())
                        }
                        _ => prop_json(&p),
                    };
                    o.insert((*key).to_string(), value);
                    break;
                }
            }
        }
    }
    (!o.is_empty()).then_some(Value::Object(o))
}

/// The axis label size a custom theme over a Fluent 2 base theme gives visual `v`: its type's entry,
/// else the `*` one.
fn custom_axis_size(t: &Theme, v: &Visual, object: &str, names: &[&str]) -> Option<Value> {
    let styles = t.styles.last().filter(|_| t.fluent2 && t.custom_styles)?;
    [v.visual_type.as_deref().unwrap_or("*"), "*"]
        .into_iter()
        .filter_map(|ty| styles.get(ty)?.get("*")?.get(object)?.get(0))
        .flat_map(|entry| names.iter().filter_map(|n| prop(entry, n, true, Some(t))))
        .find(|p| matches!(p, Prop::Num(_)))
        .map(|p| prop_json(&p))
}

/// The snapshot `format` of a visual, `null` when nothing is set.
pub(crate) fn visual_format(v: &Visual, theme: Option<&Theme>) -> Value {
    let mut o = Map::new();
    let axis: &[PropMap<'_>] = &[
        ("show", &["show"]),
        ("title", &["showAxisTitle"]),
        ("title_text", &["titleText"]),
        ("min", &["start"]),
        ("max", &["end"]),
        ("log", &["logAxisScale"]),
        ("gridlines", &["gridlineShow"]),
        ("gridline_color", &["gridlineColor"]),
        ("gridline_width", &["gridlineThickness"]),
        ("gridline_style", &["gridlineStyle"]),
        ("labels_color", &["labelColor"]),
        ("title_color", &["titleColor"]),
        ("font_size", &["fontSize"]),
        ("font_family", &["fontFamily"]),
        ("bold", &["bold"]),
        ("italic", &["italic"]),
        ("display_units", &["labelDisplayUnits"]),
        ("precision", &["labelPrecision"]),
        // category layout (categoryAxis): bar gaps, minimum category width, label room
        ("inner_padding", &["innerPadding"]),
        ("category_width", &["preferredCategoryWidth"]),
        ("max_margin", &["maxMarginFactor"]),
        ("concatenate", &["concatenateLabels"]),
        ("axis_type", &["axisType"]),
    ];
    // the secondary value axis of combo, line and area charts (valueAxis `sec*` properties)
    let axis2: &[PropMap<'_>] = &[
        ("show", &["secShow"]),
        ("title", &["secShowAxisTitle"]),
        ("title_text", &["secTitleText"]),
        ("min", &["secStart"]),
        ("max", &["secEnd"]),
        ("log", &["secLogAxisScale"]),
        ("labels_color", &["secLabelColor"]),
        ("font_size", &["secFontSize"]),
        ("font_family", &["secFontFamily"]),
        ("bold", &["secBold"]),
        ("italic", &["secItalic"]),
        ("display_units", &["secLabelDisplayUnits"]),
        ("precision", &["secLabelPrecision"]),
    ];
    // a funnel's names take `color`, not `labelColor`
    let stages: Vec<PropMap<'_>> = axis
        .iter()
        .map(|(key, names)| match *key {
            "labels_color" => (*key, &["color", "labelColor"][..]),
            _ => (*key, *names),
        })
        .collect();
    let of_funnel = v
        .visual_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("funnel"));
    let objects: [(&str, &str, &[PropMap<'_>]); 11] = [
        (
            "title",
            "title",
            &[
                ("show", &["show"]),
                ("font_size", &["fontSize"]),
                ("color", &["fontColor"]),
                ("background", &["background"]),
                ("alignment", &["alignment"]),
                ("wrap", &["titleWrap"]),
                ("font_family", &["fontFamily"]),
                ("bold", &["bold"]),
                ("italic", &["italic"]),
                ("underline", &["underline"]),
            ],
        ),
        (
            "background",
            "background",
            &[
                ("show", &["show"]),
                ("color", &["color"]),
                ("transparency", &["transparency"]),
            ],
        ),
        (
            "border",
            "border",
            &[
                ("show", &["show"]),
                ("color", &["color"]),
                ("radius", &["radius"]),
                ("width", &["width"]),
            ],
        ),
        (
            "shadow",
            "dropShadow",
            &[
                ("show", &["show"]),
                ("color", &["color"]),
                ("transparency", &["transparency"]),
                ("angle", &["angle"]),
                ("distance", &["shadowDistance"]),
                ("blur", &["shadowBlur"]),
            ],
        ),
        (
            "legend",
            "legend",
            &[
                ("show", &["show"]),
                ("position", &["position"]),
                ("title", &["showTitle"]),
                ("title_text", &["titleText"]),
                ("labels_color", &["labelColor"]),
                ("font_size", &["fontSize"]),
            ],
        ),
        (
            "subtitle",
            "subTitle",
            &[
                ("show", &["show"]),
                ("text", &["text"]),
                ("font_size", &["fontSize"]),
                ("color", &["fontColor"]),
                ("alignment", &["alignment"]),
                ("wrap", &["titleWrap"]),
                ("font_family", &["fontFamily"]),
                ("bold", &["bold"]),
                ("italic", &["italic"]),
                ("underline", &["underline"]),
            ],
        ),
        (
            "divider",
            "divider",
            &[
                ("show", &["show"]),
                ("color", &["color"]),
                ("width", &["width"]),
                ("style", &["style"]),
            ],
        ),
        ("x_axis", "categoryAxis", if of_funnel { &stages } else { axis }),
        ("y_axis", "valueAxis", axis),
        ("y2_axis", "valueAxis", axis2),
        (
            "padding",
            "padding",
            &[
                ("top", &["top"]),
                ("bottom", &["bottom"]),
                ("left", &["left"]),
                ("right", &["right"]),
            ],
        ),
    ];
    for (key, object, props) in objects {
        if let Some(x) = object_json(v, theme, object, props) {
            o.insert(key.into(), x);
        }
    }
    // Axis label sizes: the visual's own, else the custom theme's when the report has no base theme
    // (Desktop 2.160.1233.0 drew `*` categoryAxis and valueAxis sizes of 14 and 6 pt, 2026-12-10)
    // or a Fluent 2 one (Desktop 2.161 drew the 10.5 pt of a custom theme's `*` categoryAxis over
    // Fluent2-CY26SU11, G334; Desktop 2.158 ignored it), else the renderer's (a base theme's sizes
    // were not observed to count, docs/formats/chart-labels.md).
    if !theme.is_some_and(|t| t.classic) {
        for (key, object, props) in objects {
            if !key.ends_with("_axis") {
                continue;
            }
            let size = object_json(v, None, object, props)
                .and_then(|x| x.get("font_size").cloned())
                .or_else(|| {
                    let names = props.iter().find(|(k, _)| *k == "font_size")?.1;
                    custom_axis_size(theme?, v, object, names)
                });
            if let Some(Value::Object(ax)) = o.get_mut(key) {
                match size {
                    Some(size) => {
                        ax.insert("font_size".into(), size);
                    }
                    None => {
                        ax.remove("font_size");
                    }
                }
            }
        }
    }
    // A theme's gridlines go with the value axis: on a visual whose own value axis is off, only
    // the visual's own `gridlineShow` turns them on. Desktop 2.161 drew none on a column chart
    // whose custom theme sets `*` valueAxis gridlineShow true (G334).
    let own_grid = object_json(v, None, "valueAxis", axis).is_some_and(|x| x.get("gridlines").is_some());
    if !own_grid
        && let Some(Value::Object(ax)) = o.get_mut("y_axis")
        && ax.get("show") == Some(&json!(false))
        && ax.get("gridlines") == Some(&json!(true))
    {
        ax.remove("gridlines");
    }
    // buttons: the fill and text style, theme included (the snapshot `button` has the visual's own)
    if v.visual_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("actionButton"))
    {
        let fill: &[PropMap<'_>] = &[
            ("show", &["show"]),
            ("color", &["fillColor"]),
            ("transparency", &["transparency"]),
        ];
        let text: &[PropMap<'_>] = &[
            ("color", &["fontColor"]),
            ("font_size", &["fontSize"]),
            ("font_family", &["fontFamily"]),
            ("bold", &["bold"]),
        ];
        for (key, object, props) in [("button_fill", "fill", fill), ("button_text", "text", text)] {
            if let Some(x) = object_json(v, theme, object, props) {
                o.insert(key.into(), x);
            }
        }
    }
    let labels = object_json(v, theme, "labels", &[("show", &["show"])]);
    if let Some(show) = labels
        .as_ref()
        .and_then(|l| l.get("show"))
        .and_then(Value::as_bool)
    {
        o.insert("data_labels".into(), json!(show));
    }
    render_keys::add(&mut o, v, theme);
    if o.is_empty() {
        Value::Null
    } else {
        Value::Object(o)
    }
}

/// The page background color: the page's `background` object (unless fully transparent), else
/// the theme's page style; `null` when neither sets one.
pub(crate) fn page_background(p: &Page, theme: Option<&Theme>) -> Value {
    let page_entry = p
        .extra
        .get("objects")
        .and_then(|o| o.get("background"))
        .and_then(|b| b.get(0));
    let theme_entries: Vec<&Value> = theme
        .map(|t| {
            t.styles
                .iter()
                .filter_map(|s| {
                    s.get("page")
                        .and_then(|x| x.get("*"))
                        .and_then(|x| x.get("background"))
                        .and_then(|x| x.get(0))
                })
                .collect()
        })
        .unwrap_or_default();
    // highest priority first
    let mut candidates: Vec<(&Value, bool)> = Vec::new();
    if let Some(e) = page_entry {
        candidates.push((e, false));
    }
    candidates.extend(theme_entries.into_iter().rev().map(|e| (e, true)));
    for (entry, from_theme) in candidates {
        let transparent = matches!(
            prop(entry, "transparency", from_theme, theme),
            Some(Prop::Num(x)) if x >= 100.0
        );
        if let Some(Prop::Color(c)) = prop(entry, "color", from_theme, theme) {
            return if transparent { Value::Null } else { json!(c) };
        }
    }
    Value::Null
}

/// Entries of page object `object` (`background`, `outspace`), lowest priority first: the
/// theme's `visualStyles.page.*` (base then custom), then the page's own `objects`.
pub(crate) fn page_entries<'a>(
    p: &'a Page,
    theme: Option<&'a Theme>,
    object: &str,
) -> Vec<(&'a Value, bool)> {
    let mut out: Vec<(&Value, bool)> = theme
        .map(|t| {
            t.styles
                .iter()
                .filter_map(|s| {
                    s.get("page")
                        .and_then(|x| x.get("*"))
                        .and_then(|x| x.get(object))
                        .and_then(|x| x.get(0))
                })
                .map(|e| (e, true))
                .collect()
        })
        .unwrap_or_default();
    if let Some(e) = p
        .extra
        .get("objects")
        .and_then(|o| o.get(object))
        .and_then(|b| b.get(0))
    {
        out.push((e, false));
    }
    out
}

/// The highest-priority value of property `name` among `entries` (lowest priority first).
fn last_prop(entries: &[(&Value, bool)], name: &str, theme: Option<&Theme>) -> Option<Prop> {
    entries
        .iter()
        .rev()
        .find_map(|(e, from_theme)| prop(e, name, *from_theme, theme))
}

/// The page wallpaper (`outspace`) color and transparency (0–100).
pub(crate) fn page_wallpaper(p: &Page, theme: Option<&Theme>) -> (Option<String>, Option<f64>) {
    let entries = page_entries(p, theme, "outspace");
    let color = match last_prop(&entries, "color", theme) {
        Some(Prop::Color(c)) => Some(c),
        _ => None,
    };
    let transparency = match last_prop(&entries, "transparency", theme) {
        Some(Prop::Num(x)) => Some(x.clamp(0.0, 100.0)),
        _ => None,
    };
    (color, transparency)
}

/// The transparency of a page's own colour where neither the page nor a theme file says one, under a Fluent 2 base
/// theme: Power BI Desktop 2.161.851.0 showed `#1F1F1F` as `#3B3B3B`, an eighth of white (2027-01-01, G1500).
const UNSAID_PAGE_TRANSPARENCY: f64 = 12.5;

/// The page background transparency (0–100), when the page or the theme sets one.
pub(crate) fn page_background_transparency(p: &Page, theme: Option<&Theme>) -> Option<f64> {
    if let Some(t) = theme.filter(|t| t.fluent2) {
        let entries = page_entries(p, theme, "background");
        let own = entries.iter().find(|(_, from_theme)| !from_theme);
        let colored = own.is_some_and(|(e, _)| {
            let has = |k: &str| e.get("properties").is_some_and(|p| p.get(k).is_some());
            has("color") && !has("image")
        });
        // (the first styles are BIcraft's measure of the base theme, for the base theme's own colour)
        let measured = t.styles.first().and_then(|s| s.pointer("/page/*/background/0"));
        let said = entries
            .iter()
            .filter(|(e, _)| !measured.is_some_and(|m| std::ptr::eq(m, *e)))
            .any(|(e, from_theme)| prop(e, "transparency", *from_theme, theme).is_some());
        if colored && !said {
            return Some(UNSAID_PAGE_TRANSPARENCY);
        }
    }
    match last_prop(&page_entries(p, theme, "background"), "transparency", theme) {
        Some(Prop::Num(x)) => Some(x.clamp(0.0, 100.0)),
        _ => None,
    }
}

/// Every entry of the theme's `visualStyles.*.*.<object>` then `visualStyles.page.*.<object>`
/// (base then custom theme), lowest priority first: the Filters pane's `outspacePane` and
/// `filterCard` defaults (the public theme schema puts them under `page`, Microsoft Learn's
/// example under `*`).
pub(crate) fn theme_object_entries<'a>(theme: Option<&'a Theme>, object: &str) -> Vec<&'a Value> {
    let mut out = Vec::new();
    for styles in theme.map(|t| t.styles.as_slice()).unwrap_or_default() {
        for key in ["*", "page"] {
            if let Some(list) = styles
                .get(key)
                .and_then(|s| s.get("*"))
                .and_then(|s| s.get(object))
                .and_then(Value::as_array)
            {
                out.extend(list.iter().take(64).filter(|e| e.is_object()));
            }
        }
    }
    out
}

/// Property `name` of a formatting entry as plain JSON (a colour as `#RRGGBB`, a number, a
/// boolean, a text): a theme entry (`from_theme`) holds plain values, a report entry PBIR
/// literals under `properties`.
pub(crate) fn entry_value(
    entry: &Value,
    name: &str,
    from_theme: bool,
    theme: Option<&Theme>,
) -> Option<Value> {
    prop(entry, name, from_theme, theme).map(|p| prop_json(&p))
}

/// What the theme's styles for the visuals of type `ty` alone say of `object`, the last theme's.
pub(crate) fn type_entry<'a>(theme: Option<&'a Theme>, ty: &str, object: &str) -> Option<&'a Value> {
    theme?
        .styles
        .iter()
        .rev()
        .find_map(|s| s.get(ty)?.get("*")?.get(object)?.get(0))
}

/// Style sources of visual object `object`, lowest priority first (see `sources`).
pub(crate) fn visual_sources<'a>(
    v: &'a Visual,
    theme: Option<&'a Theme>,
    object: &str,
) -> Vec<(&'a Value, bool)> {
    sources(v, theme, object)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_and_shades() {
        assert_eq!(literal("14D"), Some(Prop::Num(14.0)));
        assert_eq!(literal("12L"), Some(Prop::Num(12.0)));
        assert_eq!(literal("'It''s'"), Some(Prop::Text("It's".into())));
        assert_eq!(literal("true"), Some(Prop::Bool(true)));
        assert_eq!(literal("x"), None);
        assert_eq!(
            literal("datetime'2026-01-01T00:00:00'"),
            Some(Prop::Text("2026-01-01T00:00:00".into()))
        );
        assert_eq!(shade("#000000", 0.5), "#808080");
        assert_eq!(shade("#FFFFFF", -0.5), "#808080");
        assert_eq!(shade("red", 0.5), "red");
        assert_eq!(
            first_font("'Segoe UI Semibold', wf_segoe-ui_semibold"),
            Some("Segoe UI Semibold".into())
        );
    }
}
