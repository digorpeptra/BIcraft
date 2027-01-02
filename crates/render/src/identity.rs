//! A visual identity (docs/formats/visual-identity.md): the settings by which a report's visuals
//! look like nobody else's: fills, outline and shadow, the shape of the bars, the texts, the ground
//! and the colour that stands out. A finished layout is dressed with it ([`dress`]), and its ground
//! and its own title are drawn around it ([`within`]). Without a setting nothing here runs.
//!
//! [`KEYS`] is the one table of the settings: the engine declares the visuals' format properties, the
//! TypeScript's table (`identity_keys.ts`) and the commands from it. The TypeScript twins are
//! `crates/engine/src/visual_runtime/identity.ts` and `marks.ts`; the engine's tests hold the
//! drawings equal.
//!
//! Role: render visual colour

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::canvas::{Canvas, high_contrast_on};
use crate::charts::Bx;
use crate::data::Ctx;
use crate::look::{Look, Tint, clip_to, contrast, mix, text_w, width_units};
use crate::motif::{Motifs, Shape};
use crate::pictures::Pic;
use crate::spec::{Deco, Prim, r2};

/// What a setting holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Color,
    /// A number between two bounds: one outside is brought to the nearer.
    Number(f64, f64),
    Flag,
    Text,
    /// Icons, as JSON (`crate::value_icons`, `crate::motif`): a format pane has its own way to set them.
    List,
    /// Colours by name (`crate::named`): `North = #D9820B; South = #117568`.
    Names,
    Family,
    /// One of the values, each with its English name.
    Choice(&'static [(&'static str, &'static str)]),
}

/// A setting: its section, its key and its name in English.
#[derive(Debug, Clone, Copy)]
pub struct Key {
    pub section: &'static str,
    pub key: &'static str,
    pub kind: Kind,
    pub name: &'static str,
}

/// The sections, with their names in English.
pub const SECTIONS: [(&str, &str); 14] = [
    ("bars", "Bars"),
    ("fills", "Fill"),
    ("edges", "Outline and shadow"),
    ("title", "Title"),
    ("values", "All values"),
    ("names", "All names"),
    ("ground", "Background and lines"),
    ("accent", "What stands out"),
    ("icons", "Icons"),
    ("titleZone", "Title zone"),
    ("legendZone", "Legend zone"),
    ("chartZone", "Chart zone"),
    ("axesZone", "Axes zone"),
    ("noticeZone", "Notice zone"),
];

/// The sections that say where the parts of a visual stand (`crate::zones`): no colour nor shape, so
/// high contrast keeps them.
pub const ZONES: [&str; 5] = ["titleZone", "legendZone", "chartZone", "axesZone", "noticeZone"];

const TURN: Kind = Kind::Choice(&[("down", "Downwards"), ("right", "To the right")]);
const STYLE: Kind = Kind::Choice(&[("solid", "Solid"), ("dashed", "Dashed"), ("dotted", "Dotted")]);
const WEIGHT: Kind = Kind::Number(100.0, 900.0);
const SPACING: Kind = Kind::Number(-3.0, 20.0);
const SIZE: Kind = Kind::Number(6.0, 60.0);

const SIDE: Kind = Kind::Choice(&[
    ("top", "Top"),
    ("bottom", "Bottom"),
    ("left", "Left"),
    ("right", "Right"),
    ("free", "Placed freely"),
]);
const UNIT: Kind = Kind::Choice(&[("percent", "Percent of the visual"), ("pixels", "Pixels")]);
const ALIGN: Kind = Kind::Choice(&[("start", "Start"), ("center", "Center"), ("end", "End")]);
const EXTENT: Kind = Kind::Number(1.0, 2000.0);
const PLACE: Kind = Kind::Number(0.0, 100.0);
const LENGTH: Kind = Kind::Number(1.0, 100.0);
const INSET: Kind = Kind::Number(0.0, 60.0);

const IMAGE_SIZE: Kind = Kind::Number(1.0, 1000.0);
const IMAGE_UNIT: Kind = Kind::Choice(&[("percent", "Percent of the image"), ("points", "Points")]);
const REPEAT: Kind = Kind::Choice(&[
    ("side", "Side by side"),
    ("bricks", "Each row moved by half"),
    ("mirror", "Mirrored, edge to edge"),
    ("whole", "Once, whole"),
    ("cover", "Once, filling the shape"),
]);
const START: Kind = Kind::Choice(&[("shape", "From each shape"), ("visual", "From the visual")]);
const INK: Kind = Kind::Choice(&[("own", "Its own"), ("mark", "The color of the mark")]);
const GROUND_INK: Kind = Kind::Choice(&[("own", "Its own"), ("mark", "The color of the texts")]);

const MOTIF_SIZE: Kind = Kind::Number(6.0, 200.0);
const ROWS: Kind = Kind::Choice(&[("bricks", "Each row moved by half"), ("straight", "Straight")]);
const MOTIF_INK: Kind = Kind::Choice(&[
    ("auto", "The one that reads best"),
    ("white", "White"),
    ("dark", "Dark"),
    ("lighter", "Lighter than the color"),
    ("darker", "Darker than the color"),
    ("own", "One color"),
]);
const WHERE: Kind = Kind::Choice(&[("visual", "The whole visual"), ("chart", "The chart alone")]);

const fn key(section: &'static str, key: &'static str, kind: Kind, name: &'static str) -> Key {
    Key {
        section,
        key,
        kind,
        name,
    }
}

/// Every setting, by section.
pub const KEYS: &[Key] = &[
    key(
        "fills",
        "kind",
        Kind::Choice(&[
            ("plain", "Plain"),
            ("gradient", "Gradient"),
            ("hatched", "Hatched"),
            ("dotted", "Dots"),
            ("lines", "Lines"),
            ("bricks", "Bricks"),
            ("image", "Image"),
            ("motif", "Small motif on the color"),
        ]),
        "Fill",
    ),
    key("fills", "color1", Kind::Color, "Color 1"),
    key("fills", "color2", Kind::Color, "Color 2"),
    key("fills", "color3", Kind::Color, "Color 3"),
    key("fills", "color4", Kind::Color, "Color 4"),
    key("fills", "color5", Kind::Color, "Color 5"),
    key("fills", "color6", Kind::Color, "Color 6"),
    key("fills", "color7", Kind::Color, "Color 7"),
    key("fills", "color8", Kind::Color, "Color 8"),
    key("fills", "to", Kind::Color, "Gradient to"),
    key("fills", "turn", TURN, "Gradient direction"),
    key("fills", "ink", Kind::Color, "Pattern ink"),
    key("fills", "paper", Kind::Color, "Pattern paper"),
    key("fills", "scale", Kind::Number(50.0, 400.0), "Pattern scale (%)"),
    key("fills", "image1", Kind::Text, "Image"),
    key("fills", "image2", Kind::Text, "Image of color 2"),
    key("fills", "image3", Kind::Text, "Image of color 3"),
    key("fills", "image4", Kind::Text, "Image of color 4"),
    key("fills", "imageSize", IMAGE_SIZE, "Image size"),
    key("fills", "imageUnit", IMAGE_UNIT, "Unit of the size"),
    key("fills", "imageRepeat", REPEAT, "Repetition"),
    key(
        "fills",
        "imageGap",
        Kind::Number(0.0, 200.0),
        "Space between two (px)",
    ),
    key(
        "fills",
        "imageTurn",
        Kind::Number(-180.0, 180.0),
        "Turn (degrees)",
    ),
    key("fills", "imageStart", START, "Start"),
    key("fills", "imageInk", INK, "Image colors"),
    key(
        "fills",
        "imageOpacity",
        Kind::Number(0.0, 100.0),
        "Image opacity (%)",
    ),
    key("fills", "named", Kind::Names, "Colors by name"),
    key("fills", "motifs", Kind::List, "Motifs"),
    key("fills", "motifSize", MOTIF_SIZE, "Motif size (px)"),
    key(
        "fills",
        "motifGap",
        Kind::Number(0.0, 200.0),
        "Space between two (px)",
    ),
    key("fills", "motifRows", ROWS, "Rows of motifs"),
    key(
        "fills",
        "motifTurn",
        Kind::Number(-180.0, 180.0),
        "Turn (degrees)",
    ),
    key("fills", "motifInk", MOTIF_INK, "Motif ink"),
    key("fills", "motifColor", Kind::Color, "Motif color"),
    key(
        "fills",
        "motifStrength",
        Kind::Number(0.0, 100.0),
        "Motif strength (%)",
    ),
    key("edges", "color", Kind::Color, "Outline color"),
    key("edges", "width", Kind::Number(0.0, 10.0), "Outline width"),
    key(
        "edges",
        "shadow",
        Kind::Choice(&[("none", "None"), ("soft", "Soft"), ("hard", "Hard")]),
        "Shadow",
    ),
    key("edges", "shadowColor", Kind::Color, "Shadow color"),
    key(
        "edges",
        "shadowX",
        Kind::Number(-30.0, 30.0),
        "Shadow offset across",
    ),
    key(
        "edges",
        "shadowY",
        Kind::Number(-30.0, 30.0),
        "Shadow offset down",
    ),
    key("edges", "shadowBlur", Kind::Number(0.0, 30.0), "Shadow blur"),
    key("bars", "round", Kind::Number(0.0, 100.0), "Rounding (%)"),
    key(
        "bars",
        "ends",
        Kind::Choice(&[("value", "At the value"), ("both", "Both")]),
        "Rounded ends",
    ),
    key("bars", "slant", Kind::Number(0.0, 60.0), "Slant of the end (px)"),
    key(
        "bars",
        "shape",
        Kind::Choice(&[
            ("square", "Square"),
            ("rounded", "Rounded"),
            ("pill", "Pill"),
            ("slanted", "Slanted end"),
        ]),
        "Bar ends",
    ),
    key("bars", "size", Kind::Number(0.0, 60.0), "Rounding or slant (px)"),
    key("title", "show", Kind::Flag, "Title in the visual"),
    key("title", "text", Kind::Text, "Title text"),
    key("title", "subtitle", Kind::Text, "Subtitle text"),
    key("title", "family", Kind::Family, "Font"),
    key("title", "weight", WEIGHT, "Font weight"),
    key("title", "size", Kind::Number(8.0, 96.0), "Text size"),
    key("title", "spacing", SPACING, "Letter spacing"),
    key("title", "capitals", Kind::Flag, "Capitals"),
    key("title", "color", Kind::Color, "Color"),
    key("values", "family", Kind::Family, "Font"),
    key("values", "weight", WEIGHT, "Font weight"),
    key("values", "size", SIZE, "Text size"),
    key("values", "spacing", SPACING, "Letter spacing"),
    key("values", "color", Kind::Color, "Color"),
    key(
        "values",
        "place",
        Kind::Choice(&[("outside", "Outside the bar"), ("inside", "Inside the bar")]),
        "Place of the values",
    ),
    key(
        "values",
        "figures",
        Kind::Choice(&[
            ("font", "The font's own"),
            ("lining", "Lining"),
            ("old", "Old style"),
        ]),
        "Figures",
    ),
    key("names", "family", Kind::Family, "Font"),
    key("names", "weight", WEIGHT, "Font weight"),
    key("names", "size", SIZE, "Text size"),
    key("names", "spacing", SPACING, "Letter spacing"),
    key("names", "capitals", Kind::Flag, "Capitals"),
    key("names", "color", Kind::Color, "Color"),
    key("ground", "color", Kind::Color, "Background color"),
    key("ground", "to", Kind::Color, "Gradient to"),
    key("ground", "turn", TURN, "Gradient direction"),
    key("ground", "grain", Kind::Flag, "Paper grain"),
    key("ground", "image", Kind::Text, "Background image"),
    key("ground", "imageSize", IMAGE_SIZE, "Image size"),
    key("ground", "imageUnit", IMAGE_UNIT, "Unit of the size"),
    key("ground", "imageRepeat", REPEAT, "Repetition"),
    key(
        "ground",
        "imageGap",
        Kind::Number(0.0, 200.0),
        "Space between two (px)",
    ),
    key(
        "ground",
        "imageTurn",
        Kind::Number(-180.0, 180.0),
        "Turn (degrees)",
    ),
    key("ground", "imageInk", GROUND_INK, "Image colors"),
    key(
        "ground",
        "imageOpacity",
        Kind::Number(0.0, 100.0),
        "Image opacity (%)",
    ),
    key("ground", "motifs", Kind::List, "Motifs"),
    key("ground", "motifSize", MOTIF_SIZE, "Motif size (px)"),
    key(
        "ground",
        "motifGap",
        Kind::Number(0.0, 200.0),
        "Space between two (px)",
    ),
    key("ground", "motifRows", ROWS, "Rows of motifs"),
    key(
        "ground",
        "motifTurn",
        Kind::Number(-180.0, 180.0),
        "Turn (degrees)",
    ),
    key("ground", "motifInk", MOTIF_INK, "Motif ink"),
    key("ground", "motifColor", Kind::Color, "Motif color"),
    key(
        "ground",
        "motifStrength",
        Kind::Number(0.0, 100.0),
        "Motif strength (%)",
    ),
    key("ground", "motifWhere", WHERE, "Where"),
    key("ground", "margin", Kind::Number(0.0, 40.0), "Margin"),
    key(
        "ground",
        "corner",
        Kind::Number(0.0, 60.0),
        "Rounded corners (px)",
    ),
    key("ground", "edgeColor", Kind::Color, "Outline color"),
    key("ground", "edgeWidth", Kind::Number(0.0, 10.0), "Outline width"),
    key(
        "ground",
        "shadow",
        Kind::Choice(&[("none", "None"), ("soft", "Soft"), ("hard", "Hard")]),
        "Shadow",
    ),
    key("ground", "shadowColor", Kind::Color, "Shadow color"),
    key("ground", "shadowSize", Kind::Number(0.0, 30.0), "Shadow size"),
    key("ground", "page", Kind::Color, "Page color"),
    key("ground", "rule", Kind::Number(0.0, 12.0), "Rule above the title"),
    key("ground", "ruleColor", Kind::Color, "Rule color"),
    key(
        "ground",
        "grid",
        Kind::Choice(&[("shown", "As the visual"), ("none", "None")]),
        "Gridlines",
    ),
    key("ground", "gridColor", Kind::Color, "Gridline color"),
    key("ground", "gridWidth", Kind::Number(0.5, 10.0), "Gridline width"),
    key("ground", "gridStyle", STYLE, "Gridline style"),
    key("ground", "axisColor", Kind::Color, "Axis line color"),
    key("ground", "axisWidth", Kind::Number(0.0, 10.0), "Axis line width"),
    key("ground", "axisStyle", STYLE, "Axis line style"),
    key(
        "accent",
        "on",
        Kind::Choice(&[
            ("none", "None"),
            ("largest", "The largest"),
            ("smallest", "The smallest"),
            ("last", "The last"),
            ("named", "The one named"),
        ]),
        "What stands out",
    ),
    key("accent", "name", Kind::Text, "Its name"),
    key("accent", "color", Kind::Color, "Its color"),
    key("icons", "list", Kind::List, "Icons of the values"),
    key(
        "icons",
        "place",
        Kind::Choice(&[
            ("before", "Before the name"),
            ("after", "After the name"),
            ("instead", "In place of the name"),
            ("figure", "Over the figure"),
            ("inside", "Inside the mark"),
        ]),
        "Place",
    ),
    key("icons", "size", Kind::Number(60.0, 500.0), "Size (% of the text)"),
    key(
        "icons",
        "gap",
        Kind::Number(0.0, 200.0),
        "Distance (% of the text)",
    ),
    key(
        "icons",
        "ink",
        Kind::Choice(&[
            ("text", "The text's"),
            ("mark", "The mark's"),
            ("own", "One color"),
        ]),
        "Color of the icons",
    ),
    key("icons", "color", Kind::Color, "Its color"),
    key("icons", "disc", Kind::Flag, "On a disc"),
    key("icons", "discColor", Kind::Color, "Disc color"),
    key(
        "icons",
        "repeat",
        Kind::Number(0.0, 1e12),
        "One icon for (0: no pictogram)",
    ),
    key("titleZone", "side", SIDE, "Place"),
    key("titleZone", "size", EXTENT, "Size"),
    key("titleZone", "unit", UNIT, "Unit"),
    key("titleZone", "align", ALIGN, "Alignment"),
    key("titleZone", "margin", INSET, "Inner margin (px)"),
    key("titleZone", "x", PLACE, "Across (%)"),
    key("titleZone", "y", PLACE, "Down (%)"),
    key("titleZone", "width", LENGTH, "Width (%)"),
    key("titleZone", "height", LENGTH, "Height (%)"),
    key("titleZone", "over", Kind::Flag, "Over the chart"),
    key("legendZone", "side", SIDE, "Place"),
    key("legendZone", "size", EXTENT, "Size"),
    key("legendZone", "unit", UNIT, "Unit"),
    key("legendZone", "align", ALIGN, "Alignment"),
    key("legendZone", "margin", INSET, "Inner margin (px)"),
    key("legendZone", "x", PLACE, "Across (%)"),
    key("legendZone", "y", PLACE, "Down (%)"),
    key("legendZone", "width", LENGTH, "Width (%)"),
    key("legendZone", "height", LENGTH, "Height (%)"),
    key("legendZone", "over", Kind::Flag, "Over the chart"),
    key("chartZone", "x", PLACE, "Across (%)"),
    key("chartZone", "y", PLACE, "Down (%)"),
    key("chartZone", "width", LENGTH, "Width (%)"),
    key("chartZone", "height", LENGTH, "Height (%)"),
    key("chartZone", "margin", INSET, "Inner margin (px)"),
    key("axesZone", "beside", EXTENT, "Width beside the chart"),
    key("axesZone", "under", EXTENT, "Height under the chart"),
    key("axesZone", "unit", UNIT, "Unit"),
    key(
        "noticeZone",
        "side",
        Kind::Choice(&[("top", "Top"), ("bottom", "Bottom")]),
        "Place",
    ),
    key("noticeZone", "size", EXTENT, "Size"),
    key("noticeZone", "unit", UNIT, "Unit"),
    key("noticeZone", "align", ALIGN, "Alignment"),
    key("noticeZone", "margin", INSET, "Inner margin (px)"),
];

/// The settings of the palette's first colours.
pub const COLORS: [&str; 8] = [
    "color1", "color2", "color3", "color4", "color5", "color6", "color7", "color8",
];

/// Whether the setting is of an image of one's own: of use only once one is chosen.
pub fn of_image(k: &Key) -> bool {
    k.key.starts_with("image")
}

/// Whether the setting is of a small motif: of use only once one is chosen.
pub fn of_motif(k: &Key) -> bool {
    k.key.starts_with("motif")
}

/// Whether the setting names an image of the report (`crate::pictures`).
pub fn names_image(k: &Key) -> bool {
    matches!(
        (k.section, k.key),
        ("fills", "image1" | "image2" | "image3" | "image4") | ("ground", "image")
    )
}

/// Whether the setting is an earlier form of others: read, and shown only where it is set.
pub fn earlier(k: &Key) -> bool {
    k.section == "bars" && matches!(k.key, "shape" | "size")
}

/// The end of a bar.
#[derive(Debug, Clone, Copy, PartialEq)]
enum End {
    Straight,
    /// A part of the most there is room for: a half circle at 1.
    Round(f64),
    Pixels(f64),
    Slant(f64),
}

/// The end the identity gives the bars; none when it says nothing of it.
fn end_of(id: &Identity) -> Option<End> {
    let slant = id.num("bars", "slant").unwrap_or(0.0);
    if slant > 0.0 {
        return Some(End::Slant(slant));
    }
    if let Some(r) = id.num("bars", "round") {
        return Some(if r > 0.0 {
            End::Round(r / 100.0)
        } else {
            End::Straight
        });
    }
    let size = id.num("bars", "size");
    match id.text("bars", "shape") {
        "square" => Some(End::Straight),
        "pill" => Some(End::Round(1.0)),
        "rounded" => Some(End::Pixels(size.unwrap_or(6.0))),
        "slanted" => Some(End::Slant(size.unwrap_or(16.0))),
        _ => None,
    }
}

/// Whether the setting has a meaning in the visual of kind `kind` (`spec`, or a kind of the chart
/// visuals and the chart pack).
pub fn applies(kind: &str, k: &Key) -> bool {
    let one_of = |l: &[&str]| l.contains(&kind);
    match (k.section, k.key) {
        // the page's, which the report's theme holds
        ("ground", "page") => false,
        // bins and days are no values with a name
        ("icons", "repeat") => one_of(&["spec", "bullet"]),
        ("icons", _) => !one_of(&["histogram", "calendar"]),
        ("legendZone", _) => one_of(&[
            "spec",
            "dumbbell",
            "linearea",
            "waterfall",
            "mekko",
            "scatter",
            "venn",
            "map",
            "ring",
            "calendar",
        ]),
        ("axesZone", _) => one_of(&[
            "spec",
            "histogram",
            "bullet",
            "box_plot",
            "dumbbell",
            "waterfall",
            "mekko",
            "linearea",
            "scatter",
        ]),
        // cells, points and items, whose colour is their value or their choice
        ("fills", c) if COLORS.contains(&c) => true,
        ("fills", "named") => NAMED.contains(&kind),
        ("fills", _) => !one_of(&["calendar", "card", "slicer", "org"]),
        // a country, a bubble and a flow lie on the map: they cast nothing
        ("edges", "shadow" | "shadowColor" | "shadowX" | "shadowY" | "shadowBlur") => {
            !one_of(&["calendar", "map"])
        }
        ("edges", _) => kind != "calendar",
        ("bars", "round") if kind == "ring" => true,
        ("bars", _) => one_of(&[
            "spec",
            "histogram",
            "bullet",
            "waterfall",
            "gauge",
            "venn",
            "scatter",
            "matrix",
        ]),
        ("values", "place") => one_of(&["spec", "histogram", "bullet", "waterfall", "venn"]),
        (
            "ground",
            "grid" | "gridColor" | "gridWidth" | "gridStyle" | "axisColor" | "axisWidth" | "axisStyle",
        ) => one_of(&[
            "spec",
            "histogram",
            "bullet",
            "box_plot",
            "dumbbell",
            "waterfall",
            "mekko",
            "linearea",
            "scatter",
            "matrix",
        ]),
        ("accent", _) => one_of(&[
            "spec",
            "linearea",
            "histogram",
            "bullet",
            "box_plot",
            "dumbbell",
            "waterfall",
            "mekko",
            "scatter",
            "venn",
            "org",
            "map",
            "ring",
            "sankey",
            "calendar",
        ]),
        _ => true,
    }
}

/// The visuals whose colour that stands out may come from a measure's rule, row by row.
pub const RULED: [&str; 10] = [
    "bullet",
    "dumbbell",
    "waterfall",
    "mekko",
    "scatter",
    "ring",
    "map",
    "org",
    "sankey",
    "calendar",
];

/// The visuals whose colours tell values apart, each of which may have its own by its name (`crate::named`).
pub const NAMED: [&str; 10] = [
    "spec",
    "linearea",
    "waterfall",
    "mekko",
    "scatter",
    "venn",
    "org",
    "map",
    "sankey",
    "ring",
];

/// The format object that holds the settings of `section`.
pub fn object_of(section: &str) -> String {
    let mut c = section.chars();
    c.next()
        .map(|f| format!("id{}{}", f.to_ascii_uppercase(), c.as_str()))
        .unwrap_or_default()
}

/// A setting's value as it is drawn; `None` for one that cannot be.
pub fn checked(v: &Value, kind: Kind) -> Option<Value> {
    match kind {
        Kind::Color => {
            let c = v.as_str()?;
            crate::bvis::is_color(c).then(|| json!(c.to_ascii_uppercase()))
        }
        Kind::Number(lo, hi) => {
            let n = v.as_f64().filter(|n| n.is_finite())?;
            Some(json!(n.clamp(lo, hi)))
        }
        Kind::Flag => v.as_bool().map(Value::Bool),
        Kind::List => {
            let t = v.as_str()?;
            let ok = t.starts_with('{')
                && t.len() <= crate::value_icons::MAX_LIST
                && !t.chars().any(char::is_control);
            ok.then(|| json!(t))
        }
        Kind::Names => {
            let t = v.as_str()?;
            let ok = t.len() <= crate::value_icons::MAX_LIST
                && !t.chars().any(char::is_control)
                && !crate::named::pairs(t).is_empty();
            ok.then(|| json!(t))
        }
        Kind::Text | Kind::Family => {
            let t = v.as_str()?;
            let ok = !t.trim().is_empty() && t.chars().count() <= 200 && !t.chars().any(char::is_control);
            ok.then(|| json!(t))
        }
        Kind::Choice(l) => {
            let t = v.as_str()?;
            l.iter().any(|(value, _)| *value == t).then(|| json!(t))
        }
    }
}

/// The settings that are set, `{section: {key: value}}`, each checked.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Identity(Map<String, Value>);

impl Identity {
    /// The settings of `v` that can be drawn; `None` when none is.
    pub fn of(v: Option<&Value>) -> Option<Arc<Identity>> {
        let v = v?;
        let mut out = Map::new();
        for k in KEYS {
            let given = v.get(k.section).and_then(|s| s.get(k.key));
            let Some(x) = given.and_then(|x| checked(x, k.kind)) else {
                continue;
            };
            if let Some(s) = out
                .entry(k.section.to_string())
                .or_insert_with(|| json!({}))
                .as_object_mut()
            {
                s.insert(k.key.into(), x);
            }
        }
        if out.is_empty() {
            return None;
        }
        // the images it names, as the report holds them
        let images = crate::pictures::Known::all(v.get("images"));
        if !images.is_empty() {
            out.insert("images".into(), Value::Object(images));
        }
        Some(Arc::new(Identity(out)))
    }

    /// The settings of the drawing alone, and those of its zones ([`ZONES`]); the icons are of neither.
    pub(crate) fn parted(&self) -> (Option<Arc<Identity>>, Option<Arc<Identity>>) {
        let of = |zones: bool| {
            let m: Map<String, Value> = self
                .0
                .iter()
                .filter(|(s, _)| ZONES.contains(&s.as_str()) == zones && *s != crate::value_icons::SECTION)
                .map(|(s, v)| (s.clone(), v.clone()))
                .collect();
            // (images alone are those of icons)
            m.keys().any(|s| s != "images").then(|| Arc::new(Identity(m)))
        };
        (of(false), of(true))
    }

    /// Whether a setting of `section` is set.
    pub(crate) fn sets(&self, section: &str) -> bool {
        self.0.contains_key(section)
    }

    /// The settings as JSON.
    pub fn json(&self) -> Value {
        Value::Object(self.0.clone())
    }

    /// Whether an image the report holds is its ground.
    pub(crate) fn pictured(&self) -> bool {
        self.get("images", self.text("ground", "image")).is_some()
    }

    /// Whether it has a ground of its own colour.
    pub(crate) fn has_ground(&self) -> bool {
        self.get("ground", "color").is_some()
    }

    pub(crate) fn get(&self, section: &str, key: &str) -> Option<&Value> {
        self.0.get(section)?.get(key)
    }

    pub(crate) fn text(&self, section: &str, key: &str) -> &str {
        self.get(section, key).and_then(Value::as_str).unwrap_or("")
    }

    pub(crate) fn color(&self, section: &str, key: &str, def: &str) -> String {
        match self.text(section, key) {
            "" => def.to_string(),
            c => c.to_string(),
        }
    }

    pub(crate) fn num(&self, section: &str, key: &str) -> Option<f64> {
        self.get(section, key).and_then(Value::as_f64)
    }

    pub(crate) fn flag(&self, section: &str, key: &str) -> bool {
        self.get(section, key).and_then(Value::as_bool) == Some(true)
    }
}

/// The contrast a text keeps on its ground.
const READ: f64 = 4.5;

/// Ink `c` where it reads on the ground from `a` to `b`, else black or white.
pub(crate) fn reads(k: &Look, c: &str, a: &str, b: &str) -> String {
    if contrast(c, a).min(contrast(c, b)) >= READ {
        c.to_string()
    } else {
        k.on(a, b)
    }
}

/// The inks of a visual that sets none itself, in the identity of `settings`: its figures, its names and its
/// gridlines. `None` without a setting.
pub fn inks(settings: &Value) -> Option<[String; 3]> {
    let k = wear(Look::flat(&Value::Null, None), Identity::of(Some(settings))?);
    Some([&k.label, &k.text, &k.grid].map(|c| c.to_string()))
}

/// Look `k` in the identity `id`: its colours, its sizes and the inks that read on its ground.
pub(crate) fn wear(mut k: Look, id: Arc<Identity>) -> Look {
    let ground = id.color("ground", "color", "");
    if ground.is_empty() {
        let label = id.color("values", "color", &k.label);
        let text = id.color("names", "color", &k.text);
        k.label = Tint::new(&reads(&k, &label, &k.surface, &k.surface));
        k.text = Tint::new(&reads(&k, &text, &k.surface, &k.surface));
    } else {
        let to = id.color("ground", "to", &ground);
        k.night = contrast("#FFFFFF", &ground) >= contrast("#000000", &ground);
        let ink = match (k.night, k.minimal()) {
            (true, _) => "#F0EFEC",
            (false, true) => "#333333",
            (false, false) => "#1F1E1C",
        };
        let label = reads(&k, &id.color("values", "color", ink), &ground, &to);
        let near = |t: f64| Tint::new(&mix(&ground, &label, t));
        k.text = Tint::new(&reads(
            &k,
            &id.color("names", "color", &mix(&label, &ground, 0.2)),
            &ground,
            &to,
        ));
        k.surface = if k.card {
            mix(&ground, &label, 0.05)
        } else {
            ground.clone()
        };
        k.grid = near(0.16);
        k.axis = near(0.45);
        k.empty = near(0.08);
        k.shades = [near(0.34), near(0.26), near(0.19), near(0.13), near(0.07)];
        for c in &mut k.palette {
            *c = standing(c, &label, &ground);
        }
        k.label = Tint::new(&label);
        k.back = ground;
    }
    k.grid = Tint::new(&id.color("ground", "gridColor", &k.grid));
    k.axis = Tint::new(&id.color("ground", "axisColor", &k.axis));
    for (c, key) in k.palette.iter_mut().zip(COLORS) {
        *c = id.color("fills", key, c);
    }
    k.lead = k.palette.first().cloned().unwrap_or_default();
    k.value = id.num("values", "size").unwrap_or(k.value);
    if let Some(n) = id.num("names", "size") {
        k.name = n;
        k.tick = (n - 1.0).max(6.0);
    }
    if let Some(end) = end_of(&id) {
        k.rounded = end != End::Straight;
    }
    k.id = Some(id);
    k
}

/// `c` on `ground`, nearer to the ink `label` while it is lost there.
fn standing(c: &str, label: &str, ground: &str) -> String {
    (0..5)
        .map(|t| mix(c, label, f64::from(t) * 0.2))
        .find(|m| contrast(m, ground) >= 3.0)
        .unwrap_or_else(|| label.into())
}

/// A visual's own colour `c` (a rise, a fall) as it stands on the identity's ground.
pub(crate) fn seen(k: &Look, c: &str) -> String {
    match &k.id {
        Some(id) if !id.color("ground", "color", "").is_empty() => standing(c, &k.label, &k.back),
        _ => c.into(),
    }
}

/// Whether, how wide and in which style (`solid`, `dashed`, `dotted`) the identity of `k` draws the
/// gridlines a visual does not set.
pub(crate) fn grid_of(k: &Look) -> (bool, f64, &'static str) {
    let Some(id) = &k.id else {
        return (true, 1.0, "solid");
    };
    (
        id.text("ground", "grid") != "none",
        id.num("ground", "gridWidth").unwrap_or(1.0),
        match id.text("ground", "gridStyle") {
            "dashed" => "dashed",
            "dotted" => "dotted",
            _ => "solid",
        },
    )
}

// ---------------------------------------------------------------------------------------------
// What a layout says of its marks, and what the dress adds to them
// ---------------------------------------------------------------------------------------------

/// What a primitive is (no part of the golden form): what only helps to read is `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mark {
    #[default]
    None,
    /// A bar from the baseline at this side (`b`, `t`, `l`, `r`; empty: none).
    Bar(&'static str),
    /// Between two others.
    Block,
    /// A piece of a mosaic.
    Tile,
    /// A step of a scale of colours (a map's country, its legend): its fill is its value.
    Step,
    /// A translucent shape.
    Area,
    /// A band between two marks, a day of a calendar: it takes the colour that stands out, and nothing else.
    Flow,
    /// The shadow of shapes side by side, under all of them.
    Under,
    /// A legend's.
    Swatch,
    /// It holds texts.
    Plate,
    /// A point.
    Dot,
    /// A text that writes a value.
    Value,
}

impl Mark {
    fn filled(self) -> bool {
        matches!(
            self,
            Mark::Bar(_) | Mark::Block | Mark::Tile | Mark::Step | Mark::Area | Mark::Swatch
        )
    }

    fn shadowed(self) -> bool {
        matches!(
            self,
            Mark::Bar(_) | Mark::Block | Mark::Tile | Mark::Plate | Mark::Under
        )
    }

    fn colored(self) -> bool {
        !matches!(self, Mark::None | Mark::Swatch | Mark::Value | Mark::Under)
    }

    /// Its name in the TypeScript ("" for none).
    pub fn name(self) -> &'static str {
        match self {
            Mark::None => "",
            Mark::Bar(_) => "bar",
            Mark::Block => "block",
            Mark::Tile => "tile",
            Mark::Step => "step",
            Mark::Area => "area",
            Mark::Flow => "flow",
            Mark::Under => "under",
            Mark::Swatch => "swatch",
            Mark::Plate => "plate",
            Mark::Dot => "dot",
            Mark::Value => "value",
        }
    }
}

/// A pattern: its number in [`crate::inks::weave`], its step in pixels, its ink and its paper
/// (empty: see-through).
#[derive(Debug, Clone, PartialEq)]
pub struct Pat {
    pub n: usize,
    pub step: f64,
    pub ink: String,
    pub back: String,
}

/// A shadow: its offset, its blur (0: hard), its colour and its opacity.
#[derive(Debug, Clone, PartialEq)]
pub struct Cast {
    pub x: f64,
    pub y: f64,
    pub blur: f64,
    pub color: String,
    pub opacity: f64,
}

/// What an identity adds to a rectangle, a circle or a polygon besides the look's [`Deco`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Worn {
    pub pat: Option<Pat>,
    /// An image of one's own (`crate::pictures`).
    pub pic: Option<Box<Pic>>,
    pub cast: Option<Cast>,
    /// How far the free end leans (0: level).
    pub slant: f64,
    /// The gradient goes from left to right.
    pub turned: bool,
}

impl Worn {
    pub(crate) fn add_to(&self, m: &mut Map<String, Value>) {
        if let Some(p) = &self.pat {
            m.insert(
                "pat".into(),
                json!({"n": p.n, "s": p.step, "ink": p.ink, "back": p.back}),
            );
        }
        if let Some(p) = &self.pic {
            m.insert("pic".into(), p.json());
        }
        if let Some(c) = &self.cast {
            m.insert(
                "cast".into(),
                json!({"x": c.x, "y": c.y, "b": c.blur, "c": c.color, "o": c.opacity}),
            );
        }
        if self.slant > 0.0 {
            m.insert("slant".into(), json!(self.slant));
        }
        if self.turned {
            m.insert("turn".into(), json!("r"));
        }
    }
}

/// The fill, opacity and decoration of a mark.
fn parts(p: &mut Prim) -> Option<(&mut String, &mut f64, &mut Deco)> {
    match p {
        Prim::Rect {
            fill, opacity, deco, ..
        }
        | Prim::Circle {
            fill, opacity, deco, ..
        }
        | Prim::Poly {
            fill, opacity, deco, ..
        } => Some((fill, opacity, deco)),
        _ => None,
    }
}

impl Prim {
    /// The primitive, which is a `mark`.
    pub(crate) fn marked(mut self, mark: Mark) -> Prim {
        if let Some((_, _, d)) = parts(&mut self) {
            d.mark = mark;
        }
        self
    }

    /// What it is.
    pub fn mark(&self) -> Mark {
        match self {
            Prim::Rect { deco, .. } | Prim::Circle { deco, .. } | Prim::Poly { deco, .. } => deco.mark,
            Prim::Text { font, .. } if font.value => Mark::Value,
            _ => Mark::None,
        }
    }

    pub(crate) fn opacity(&self) -> f64 {
        match self {
            Prim::Rect { opacity, .. } | Prim::Circle { opacity, .. } | Prim::Poly { opacity, .. } => {
                *opacity
            }
            _ => 0.0,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The colour that stands out
// ---------------------------------------------------------------------------------------------

/// The colour a measure's rule gives a row that stands out, among the conditional formats.
pub(crate) const ACCENT_RULE: &str = "idAccent.color";

/// A row's drawn marks, its names, and its value where the marks' size does not say it.
#[derive(Debug, Clone, Default)]
pub(crate) struct Row {
    pub row: usize,
    pub prims: Vec<usize>,
    pub names: Vec<String>,
    pub value: Option<f64>,
    /// What is drawn with its marks in their colour (a flow's curve).
    pub with: Vec<usize>,
    /// Its colour by the rule of a measure.
    pub rule: Option<String>,
}

/// The rows of `hits` (`(row, primitive)`) in the order they are drawn, with what `about` says of
/// each.
pub(crate) fn rows_drawn(
    hits: impl Iterator<Item = (usize, usize)>,
    about: impl Fn(usize) -> (Vec<String>, Option<String>),
) -> Vec<Row> {
    let mut at: BTreeMap<usize, usize> = BTreeMap::new();
    let mut out: Vec<Row> = Vec::new();
    for (row, prim) in hits {
        let i = *at.entry(row).or_insert_with(|| {
            let (names, rule) = about(row);
            out.push(Row {
                row,
                names,
                rule,
                ..Row::default()
            });
            out.len() - 1
        });
        if let Some(r) = out.get_mut(i) {
            r.prims.push(prim);
        }
    }
    out
}

/// How large the mark is, below zero for a bar that goes down or back, how high a point stands;
/// `None` for one without a size.
fn size_of(p: &Prim) -> Option<f64> {
    match (p, p.mark()) {
        (Prim::Circle { cy, .. }, Mark::Dot) => Some(-cy),
        (Prim::Circle { r, .. }, _) => Some(*r),
        (Prim::Rect { .. }, Mark::Plate) => None,
        (Prim::Rect { w, h, .. }, m) => Some(match m {
            Mark::Bar("b") => *h,
            Mark::Bar("t") => -h,
            Mark::Bar("l") => *w,
            Mark::Bar("r") => -w,
            _ => w * h,
        }),
        _ => None,
    }
}

/// Gives the rows that stand out by the identity's `accent` its colour, and by a measure's rule the
/// rule's.
pub(crate) fn stand_out(prims: &mut [Prim], k: &Look, mut rows: Vec<Row>) {
    let Some(id) = &k.id else { return };
    let motifs = motifs_of(id).filter(Motifs::by_value);
    for r in &mut rows {
        r.prims.retain(|i| {
            prims
                .get(*i)
                .is_some_and(|p| p.mark().colored() && p.opacity() > 0.0)
        });
        // the motif of its value
        if let Some(v) = motifs.as_ref().and_then(|m| m.value(&r.names)) {
            for i in &r.prims {
                if let Some((_, _, d)) = prims.get_mut(*i).and_then(parts) {
                    d.motif = Some(v.clone());
                }
            }
        }
    }
    rows.retain(|r| !r.prims.is_empty());
    let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
    let want = id.text("accent", "name");
    let chosen: Vec<usize> = match id.text("accent", "on") {
        "last" => rows.len().checked_sub(1).into_iter().collect(),
        "named" => (0..rows.len())
            .filter(|i| {
                !want.is_empty()
                    && rows
                        .get(*i)
                        .is_some_and(|r| r.names.iter().any(|n| same(n, want)))
            })
            .collect(),
        on @ ("largest" | "smallest") => {
            let way = if on == "largest" { 1.0 } else { -1.0 };
            let all: Vec<Option<f64>> = rows
                .iter()
                .map(|r| {
                    let v = match r.value {
                        Some(v) => Some(v).filter(|v| v.is_finite()),
                        None => r.prims.first().and_then(|i| prims.get(*i)).and_then(size_of),
                    };
                    v.map(|v| way * v)
                })
                .collect();
            let best = all.iter().flatten().fold(None, |b: Option<f64>, v| {
                Some(b.map_or(*v, |b| if *v > b { *v } else { b }))
            });
            let same: Vec<usize> = (0..all.len())
                .filter(|i| best.is_some() && all.get(*i).copied().flatten() == best)
                .collect();
            // among equals none stands out
            if same.len() < all.len() || all.len() == 1 {
                same
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    };
    let color = id.color(
        "accent",
        "color",
        &k.color(if k.palette.len() > 1 { 1 } else { 0 }),
    );
    let mut paint = |r: &Row, c: &str| {
        // of a pair of points the end
        let pair = r.prims.len() > 1
            && r.prims
                .first()
                .and_then(|i| prims.get(*i))
                .is_some_and(|p| p.mark() == Mark::Dot);
        for i in r.prims.iter().skip(if pair { r.prims.len() - 1 } else { 0 }) {
            if let Some((fill, _, deco)) = prims.get_mut(*i).and_then(parts) {
                if deco.stroke == *fill {
                    deco.stroke = c.to_string();
                }
                *fill = c.to_string();
                deco.lit = true;
            }
        }
        for i in &r.with {
            match prims.get_mut(*i) {
                Some(Prim::Path { stroke, .. }) => *stroke = c.to_string(),
                Some(p) => {
                    if let Some((fill, _, deco)) = parts(p) {
                        *fill = c.to_string();
                        deco.lit = true;
                    }
                }
                None => {}
            }
        }
    };
    for r in chosen.iter().filter_map(|i| rows.get(*i)) {
        paint(r, &color);
    }
    for r in &rows {
        if let Some(c) = &r.rule {
            paint(r, c);
        }
    }
}

/// The point of a curve without markers that its identity makes stand out, among its `values` in
/// order; none among equals, nor for a name.
pub(crate) fn spot(k: &Look, values: &[Option<f64>]) -> Option<usize> {
    let on = k.id.as_ref()?.text("accent", "on");
    let known = || values.iter().enumerate().filter_map(|(i, v)| Some((i, (*v)?)));
    let way = match on {
        "last" => return known().next_back().map(|(i, _)| i),
        "largest" => 1.0,
        "smallest" => -1.0,
        _ => return None,
    };
    let best = known().fold(None, |b: Option<(usize, f64)>, (i, v)| match b {
        Some((_, x)) if way * v <= way * x => b,
        _ => Some((i, v)),
    })?;
    known().any(|(_, v)| v != best.1).then_some(best.0)
}

// ---------------------------------------------------------------------------------------------
// The dress
// ---------------------------------------------------------------------------------------------

/// Most marks drawn with a shadow of their own: past them none has one.
const MAX_CASTS: usize = 400;
/// Most pairs of a value and a bar looked at to write the value inside its bar.
const MAX_PAIRS: usize = 4_000_000;
/// What capitals take besides small letters: they are drawn that much smaller, in the room the
/// layout kept.
const CAPITALS: f64 = 0.85;
const GRAIN: usize = 9;

/// Dresses the primitives of a finished layout `w` by `h` in the identity of `k`; without one, only seats
/// the texts whose own font, chosen in a text card, is wider than the layout took it to be.
pub(crate) fn dress(prims: &mut [Prim], k: &Look, w: f64, h: f64) {
    // (a visual with its parts in their zones: its title, or its ground, takes some of its width)
    let (x0, x1) = match k.area.filter(|_| crate::zones::inside(k)) {
        Some([x, _, wide, _]) => (x, x + wide),
        None => (0.0, w),
    };
    let Some(id) = k.id.clone() else {
        let wide = |p: &Prim| matches!(p, Prim::Text { font, .. } if em_of(&font.family, 400.0) > EM);
        // (a report that holds an earlier version keeps its drawing)
        if !k.earlier && prims.iter().any(wide) {
            seat(prims, x0, x1);
        }
        return;
    };
    for p in prims.iter_mut() {
        shape(p, &id);
    }
    if !k.pills {
        place(prims, &id);
    }
    apart(prims);
    let shadowed = |p: &Prim| {
        let shape = matches!(p, Prim::Rect { .. }) || p.mark() == Mark::Under;
        p.mark().shadowed() && shape && p.opacity() > 0.0
    };
    let cast = prims.iter().filter(|p| shadowed(p)).count() <= MAX_CASTS;
    let motifs = motifs_of(&id);
    let legend = motifs.as_ref().filter(|m| m.by_value()).map(|_| told(prims));
    for p in prims.iter_mut() {
        if let (Some(l), Mark::Swatch) = (&legend, p.mark())
            && let Some((fill, _, d)) = parts(p)
        {
            d.motif = l.get(fill.as_str()).cloned().flatten();
        }
        match p {
            Prim::Text { .. } => letters(p, &id),
            Prim::Line { .. } => axis_line(p, &id, k),
            _ if p.mark() != Mark::None && p.opacity() > 0.0 => {
                let under = p.mark() == Mark::Under;
                let least = match p {
                    Prim::Rect { w, h, .. } => w.min(*h),
                    Prim::Poly { points, .. } if under => least_side(points),
                    _ => 0.0,
                };
                fill(p, &id, k, motifs.as_ref(), (w, h));
                edge(p, &id, k);
                if cast
                    && shadowed(p)
                    && let Some(c) = cast_of(&id, k, least, p.mark())
                    && let Some((_, _, d)) = parts(p)
                {
                    d.worn.get_or_insert_default().cast = Some(c);
                    d.shadow = 0.0;
                }
            }
            _ => {}
        }
    }
    seat(prims, x0, x1);
}

/// The motifs of the marks; none for another fill.
fn motifs_of(id: &Identity) -> Option<Motifs> {
    let asked = id.text("fills", "kind") == "motif";
    asked.then(|| Motifs::of(id, "fills")).flatten()
}

/// The value whose motif all the marks of a colour take: its swatch in the legend takes it too.
fn told(prims: &[Prim]) -> BTreeMap<String, Option<Arc<str>>> {
    let mut out: BTreeMap<String, Option<Arc<str>>> = BTreeMap::new();
    for p in prims {
        let (Prim::Rect { fill, deco, .. } | Prim::Circle { fill, deco, .. } | Prim::Poly { fill, deco, .. }) =
            p
        else {
            continue;
        };
        if deco.lit || !(deco.mark.filled() || deco.mark == Mark::Dot) || deco.mark == Mark::Swatch {
            continue;
        }
        out.entry(fill.clone())
            .and_modify(|m| {
                if *m != deco.motif {
                    *m = None;
                }
            })
            .or_insert_with(|| deco.motif.clone());
    }
    out
}

/// The motif of a mark over its own colour, which stays that of its value.
fn motif(p: &mut Prim, k: &Look, m: &Motifs, (w, h): (f64, f64)) {
    let at = match p {
        Prim::Rect { x, y, w, h, .. } => [*x, *y, *w, *h],
        Prim::Circle { cx, cy, r, .. } => [*cx - *r, *cy - *r, 2.0 * *r, 2.0 * *r],
        Prim::Poly { points, .. } => {
            let s = least_side(points);
            [0.0, 0.0, s, s]
        }
        _ => return,
    };
    let mark = p.mark();
    let shape = Shape {
        mark,
        at,
        rect: matches!(p, Prim::Rect { .. }),
        circle: matches!(p, Prim::Circle { .. }),
    };
    let poly = matches!(p, Prim::Poly { .. });
    // (the scale of a map's colours is a few pixels a step)
    if mark == Mark::Step && shape.rect {
        return;
    }
    let Some((fill, opacity, deco)) = parts(p) else {
        return;
    };
    if deco.lit || !(mark.filled() || mark == Mark::Dot) {
        return;
    }
    let n = k.palette.iter().position(|c| c == fill).unwrap_or(0);
    let under = mix(&k.surface, fill, opacity.clamp(0.0, 1.0));
    let Some(mut pic) = m.on(k, (deco.motif.as_deref(), n), (fill, &under), shape) else {
        return;
    };
    if poly {
        // one mosaic goes on from a part to the next
        pic.from = Some([0.0, 0.0, r2(w), r2(h)]);
    }
    deco.grad.clear();
    deco.worn.get_or_insert_default().pic = Some(Box::new(pic));
}

/// An axis's line in the identity's width and style; the other lines stay.
fn axis_line(p: &mut Prim, id: &Identity, k: &Look) {
    let Prim::Line {
        x1,
        y1,
        x2,
        y2,
        stroke,
        width,
        dash,
        ..
    } = p
    else {
        return;
    };
    if *stroke != *k.axis || *width != 1.0 || (x1 != x2 && y1 != y2) {
        return;
    }
    *width = r2(id.num("ground", "axisWidth").unwrap_or(1.0));
    *dash = match id.text("ground", "axisStyle") {
        "dashed" => Some((r2(4.0 * *width), r2(3.0 * *width))),
        "dotted" => Some((*width, r2(2.0 * *width))),
        _ => None,
    };
}

/// The free end of a bar. No point of it goes past the value: a slanted end reaches it with its
/// furthest corner and leans back by half the bar's length at most, a round one stops at it.
fn shape(p: &mut Prim, id: &Identity) {
    let Some(end) = end_of(id) else { return };
    let Prim::Rect {
        w, h, opacity, deco, ..
    } = p
    else {
        return;
    };
    if !matches!(deco.mark, Mark::Bar(_)) || *opacity <= 0.0 || deco.rx <= 0.0 || end == End::Straight {
        return;
    }
    let (across, along) = if matches!(deco.sq, "b" | "t") {
        (*w, *h)
    } else {
        (*h, *w)
    };
    let most = across.min(along) / 2.0;
    if !matches!(end, End::Slant(_)) && id.text("bars", "ends") == "both" {
        deco.sq = "";
    }
    match end {
        End::Round(part) => deco.rx = r2(most * part),
        End::Pixels(size) => deco.rx = r2(size.min(most)),
        End::Slant(size) if !deco.sq.is_empty() => {
            deco.rx = 0.0;
            let s = r2(size.min(most));
            if s > 0.0 {
                deco.worn.get_or_insert_default().slant = s;
            } else {
                deco.sq = "";
            }
        }
        _ => {}
    }
}

/// A mark's fill: a gradient or a pattern in its colour; the one that stands out stays plain.
fn fill(p: &mut Prim, id: &Identity, k: &Look, motifs: Option<&Motifs>, (w, h): (f64, f64)) {
    if let Some(m) = motifs {
        motif(p, k, m, (w, h));
        return;
    }
    let kind = id.text("fills", "kind");
    let mark = p.mark();
    let small = mark == Mark::Swatch || (mark == Mark::Step && matches!(p, Prim::Rect { .. }));
    let Some((fill, opacity, deco)) = parts(p) else {
        return;
    };
    if matches!(kind, "" | "plain" | "motif") || deco.lit || !mark.filled() {
        return;
    }
    let first = *fill == k.lead;
    if kind == "gradient" {
        // (the shade is the value)
        if mark == Mark::Step {
            return;
        }
        let to = mix(fill, &k.surface, 0.55);
        let to = if first { id.color("fills", "to", &to) } else { to };
        deco.grad = std::mem::replace(fill, to);
        if id.text("fills", "turn") == "right" {
            deco.worn.get_or_insert_default().turned = true;
        }
        return;
    }
    // a shape that lets others be seen keeps doing so
    let clear = mark == Mark::Area;
    if kind == "image" {
        let first = k.palette.iter().position(|c| c == fill).unwrap_or(0);
        let back = if clear { "" } else { &k.surface };
        let Some(mut pic) = image_of(id, first).and_then(|n| Pic::of(id, "fills", n, fill, back)) else {
            return;
        };
        if mark == Mark::Step {
            // (the shade is the value)
            pic.ink.clone_from(fill);
        }
        if small {
            pic = pic.sample();
        } else if id.text("fills", "imageStart") == "visual" {
            pic.from = Some([0.0, 0.0, r2(w), r2(h)]);
        }
        deco.grad.clear();
        deco.worn.get_or_insert_default().pic = Some(Box::new(pic));
        if clear {
            *opacity = r2((*opacity * 3.0).min(1.0));
        }
        return;
    }
    let (n, step) = match kind {
        "hatched" => (1, 7.0),
        "dotted" => (6, 8.0),
        "lines" => (3, 6.0),
        _ => (8, 8.0),
    };
    let scale = id.num("fills", "scale").unwrap_or(100.0) / 100.0 * if small { 0.6 } else { 1.0 };
    let own = |key: &str, def: &str| {
        if first {
            id.color("fills", key, def)
        } else {
            def.to_string()
        }
    };
    deco.grad.clear();
    deco.worn.get_or_insert_default().pat = Some(Pat {
        n,
        step: r2((step * scale).max(2.0)),
        ink: own("ink", fill),
        back: if clear {
            String::new()
        } else {
            own("paper", &k.surface)
        },
    });
    if clear {
        *opacity = r2((*opacity * 3.0).min(1.0));
    }
}

/// The image of the marks in the `n`-th colour: each its own while there are several, coming round again.
fn image_of(id: &Identity, n: usize) -> Option<&str> {
    let held: Vec<&str> = ["image1", "image2", "image3", "image4"]
        .into_iter()
        .map(|key| id.text("fills", key))
        .filter(|name| !name.is_empty() && id.get("images", name).is_some())
        .collect();
    held.get(n.checked_rem(held.len())?).copied()
}

/// The outline of a mark without one of its own: thin round a pattern and a stencil, wider round an image in
/// its own colours, whose mark is told by it.
fn thin(id: &Identity) -> f64 {
    let own = id.text("fills", "kind") == "image" && id.text("fills", "imageInk") != "mark";
    if own { 2.0 } else { 1.0 }
}

/// A mark's outline, inside the mark so that its end stays at its value; a pattern without one has a
/// thin line of its ink.
fn edge(p: &mut Prim, id: &Identity, k: &Look) {
    let mark = p.mark();
    let least = match p {
        Prim::Circle { r, .. } => *r,
        Prim::Rect { w, h, .. } => w.min(*h),
        // a small country is not lost under its outline
        Prim::Poly { points, .. } if mark == Mark::Step => least_side(points) / 2.0,
        _ => f64::INFINITY,
    };
    let set = id.num("edges", "width");
    let Some((fill, _, deco)) = parts(p) else { return };
    let worn = deco.worn.as_ref();
    let pat = worn.and_then(|w| w.pat.as_ref()).map(|p| p.ink.clone());
    let pat = pat.or_else(|| {
        worn.and_then(|w| w.pic.as_ref())
            .filter(|p| !p.motif)
            .map(|_| fill.clone())
    });
    if deco.own || matches!(mark, Mark::Under | Mark::Flow) || (set.is_none() && pat.is_none()) {
        return;
    }
    let width = set.unwrap_or(thin(id));
    let most = match mark {
        Mark::Swatch | Mark::Dot => 1.5,
        Mark::Step => 2.0,
        _ => f64::INFINITY,
    };
    let width = r2(width.min(most).min(least / 3.0));
    if width <= 0.0 {
        // (two countries of one shade are told by their border)
        if !matches!(mark, Mark::Dot | Mark::Step) {
            deco.stroke.clear();
        }
        return;
    }
    deco.stroke = match (set, pat) {
        (None, Some(ink)) => ink,
        _ => id.color("edges", "color", &k.label),
    };
    deco.sw = width;
    if let Prim::Rect { x, y, w, h, .. } = p {
        *x = r2(*x + width / 2.0);
        *y = r2(*y + width / 2.0);
        *w = r2(*w - width);
        *h = r2(*h - width);
    }
}

/// The smaller side of the box of `points`.
fn least_side(points: &[(f64, f64)]) -> f64 {
    let side = |of: fn(&(f64, f64)) -> f64| {
        let (a, b) = points
            .iter()
            .map(of)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), v| {
                (a.min(v), b.max(v))
            });
        (b - a).max(0.0)
    };
    side(|p| p.0).min(side(|p| p.1))
}

/// The outline the identity of `k` draws round a shape: its own, or a pattern's thin one.
pub(crate) fn outline_of(k: &Look) -> f64 {
    let Some(id) = &k.id else { return 0.0 };
    let pattern = !matches!(id.text("fills", "kind"), "" | "plain" | "gradient" | "motif");
    id.num("edges", "width")
        .unwrap_or(if pattern { thin(id) } else { 0.0 })
}

/// Whether the identity of `k` gives the marks a shadow.
pub(crate) fn casts(k: &Look) -> bool {
    k.id.as_ref()
        .is_some_and(|id| matches!(id.text("edges", "shadow"), "soft" | "hard"))
}

/// How round the identity of `k` makes the ends, 0 to 1; `None` when it says nothing of it.
pub(crate) fn rounding_of(k: &Look) -> Option<f64> {
    k.id.as_ref()?.num("bars", "round").map(|r| r / 100.0)
}

/// How much wider the identity of `k` writes its `part` (`names`, `values`) than the layouts take a
/// letter to be.
pub(crate) fn wider(k: &Look, part: &str) -> f64 {
    let Some(id) = &k.id else { return 1.0 };
    em_of(id.text(part, "family"), id.num(part, "weight").unwrap_or(400.0)) / EM
}

/// [`wider`] for a text of settings `t`, whose own font, when it has one, is the one drawn.
pub(crate) fn wider_in(k: &Look, part: &str, t: &crate::spec::TextOpts) -> f64 {
    if k.earlier || t.set.family.is_empty() {
        wider(k, part)
    } else {
        let weight = k.id.as_ref().and_then(|id| id.num(part, "weight"));
        em_of(&t.set.family, weight.unwrap_or(400.0)) / EM
    }
}

/// The shadow of a `mark` whose smaller side is `least`: it reaches no further than half of that, and
/// a hard one not past the value at the end of a bar, where it would read as more.
fn cast_of(id: &Identity, k: &Look, least: f64, mark: Mark) -> Option<Cast> {
    let hard = match id.text("edges", "shadow") {
        "hard" => true,
        "soft" => false,
        _ => return None,
    };
    let num = |key: &str, h: f64, s: f64| id.num("edges", key).unwrap_or(if hard { h } else { s });
    let (mut x, mut y) = (num("shadowX", 4.0, 0.0), num("shadowY", 4.0, 3.0));
    match mark {
        Mark::Bar("l") if hard => x = x.min(0.0),
        Mark::Bar("r") if hard => x = x.max(0.0),
        Mark::Bar("b") if hard => y = y.max(0.0),
        Mark::Bar("t") if hard => y = y.min(0.0),
        _ => {}
    }
    let blur = if hard { 0.0 } else { num("shadowBlur", 0.0, 8.0) };
    let t = (least / 2.0 / x.abs().max(y.abs()).max(blur).max(1.0)).min(1.0);
    Some(Cast {
        x: r2(x * t),
        y: r2(y * t),
        blur: r2(blur * t),
        color: id.color("edges", "shadowColor", if hard { &k.label } else { "#101828" }),
        opacity: if hard { 1.0 } else { 0.28 },
    })
}

/// Puts each value written at the end of its bar inside it, where the identity asks it or it would lie
/// across the end, and the bar has the room. One left beside its bar on a name goes to the bar's other
/// side, or is written smaller.
fn place(prims: &mut [Prim], id: &Identity) {
    let asked = id.text("values", "place") == "inside";
    let bars: Vec<(&'static str, [f64; 4], f64)> = prims
        .iter()
        .filter_map(|p| match p {
            Prim::Rect {
                x,
                y,
                w,
                h,
                opacity,
                deco,
                ..
            } if *opacity > 0.0 => match deco.mark {
                Mark::Bar(side) if !side.is_empty() => {
                    let lean = deco.worn.as_ref().map_or(0.0, |w| w.slant);
                    Some((side, [*x, *y, *w, *h], lean))
                }
                _ => None,
            },
            _ => None,
        })
        .collect();
    let texts = prims
        .iter()
        .filter(|p| matches!(p, Prim::Text { font, rotate, .. } if font.value && *rotate == 0.0))
        .count();
    if bars.len().saturating_mul(texts) > MAX_PAIRS {
        return;
    }
    let round = match end_of(id) {
        Some(End::Round(part)) => r2(0.15 * part),
        _ => 0.0,
    };
    let em = em_of(
        id.text("values", "family"),
        id.num("values", "weight").unwrap_or(400.0),
    );
    let names: Vec<[f64; 4]> = prims
        .iter()
        .filter(|p| matches!(p, Prim::Text { font, rotate, .. } if !font.value && *rotate == 0.0))
        .filter_map(|p| box_of(p, EM))
        .collect();
    let named = names.len().saturating_mul(texts) <= MAX_PAIRS;
    for t in prims {
        let Prim::Text {
            x: tx,
            y: ty,
            text,
            size: tsize,
            anchor,
            rotate,
            font,
            ..
        } = t
        else {
            continue;
        };
        if !font.value || *rotate != 0.0 {
            continue;
        }
        let size = *tsize;
        let wide = width_units(text) as f64 * size * em;
        let x0 = match *anchor {
            "start" => *tx,
            "end" => *tx - wide,
            _ => *tx - wide / 2.0,
        };
        let mid = x0 + wide / 2.0;
        let (top, foot) = (*ty - size / 2.0, *ty + size / 2.0);
        for (side, [x, y, w, h], lean) in &bars {
            let gap = match *side {
                "b" => y - foot,
                "t" => top - (y + h),
                "l" => x0 - (x + w),
                _ => x - (x0 + wide),
            };
            let upright = matches!(*side, "b" | "t");
            let over = if upright {
                mid > *x && mid < x + w
            } else {
                *ty > *y && *ty < y + h
            };
            let deep = if upright { size } else { wide };
            // under a slanted end, one the layout wrote inside already is still across the slope
            let least = if *lean > 0.0 { -deep - 14.0 } else { -deep };
            if !over || !(least..=14.0).contains(&gap) {
                continue;
            }
            // a slanted end is as deep there as it is at the value's nearer edge
            let cut = if upright {
                lean * ((w + wide) / (2.0 * w)).min(1.0)
            } else {
                lean * ((h + size) / (2.0 * h)).min(1.0)
            };
            let pad = 6.0 + round * w.min(*h) + cut;
            let small = if upright {
                *h < size + 2.0 * pad - cut || *w < wide + 4.0
            } else {
                *w < wide + 2.0 * pad - cut || *h < size + 2.0
            };
            if small || !(asked || gap < -1.0) {
                if upright && named {
                    let on = |y: f64, s: f64| {
                        names.iter().any(|n| {
                            n[0] < x0 + wide
                                && x0 < n[2]
                                && n[1] < y + s / 2.0 + 1.0
                                && y - s / 2.0 - 1.0 < n[3]
                        })
                    };
                    if on(*ty, size) {
                        let far = if *side == "t" {
                            y - gap.max(2.0) - size / 2.0
                        } else {
                            y + h + gap.max(2.0) + size / 2.0
                        };
                        if far >= size / 2.0 + 1.0 && !on(far, size) {
                            *ty = r2(far);
                        } else if let Some(s) = (1..=8)
                            .map(|n| size * (1.0 - f64::from(n) * 0.08))
                            .find(|s| !on(*ty - (size - s) / 2.0 * if *side == "t" { 1.0 } else { -1.0 }, *s))
                            .filter(|s| *s >= 8.0)
                        {
                            *ty = r2(*ty - (size - s) / 2.0 * if *side == "t" { 1.0 } else { -1.0 });
                            *tsize = r2(s);
                        }
                    }
                }
                break;
            }
            match *side {
                "b" => *ty = r2(y + pad + size / 2.0),
                "t" => *ty = r2(y + h - pad - size / 2.0),
                "l" => (*tx, *anchor) = (r2(x + w - pad), "end"),
                _ => (*tx, *anchor) = (r2(x + pad), "start"),
            }
            break;
        }
    }
}

/// Makes the values written in one column small enough to stand apart.
fn apart(prims: &mut [Prim]) {
    let mut columns: BTreeMap<(u64, &'static str), Vec<(f64, f64, usize)>> = BTreeMap::new();
    for (i, p) in prims.iter().enumerate() {
        if let Prim::Text {
            x,
            y,
            size,
            anchor,
            rotate,
            font,
            ..
        } = p
            && font.value
            && *rotate == 0.0
        {
            let column = columns.entry((x.to_bits(), *anchor)).or_default();
            column.push((*y, *size, i));
        }
    }
    for l in columns.values_mut() {
        l.sort_by(|a, b| a.0.total_cmp(&b.0));
        let share = l.iter().zip(l.iter().skip(1)).fold(1.0f64, |s, (a, b)| {
            let step = b.0 - a.0;
            if step > 0.0 { s.min(step / a.1.max(b.1)) } else { s }
        });
        if share >= 1.0 {
            continue;
        }
        for (_, _, i) in l {
            if let Some(Prim::Text { size, .. }) = prims.get_mut(*i) {
                *size = r2((*size * share).max(size.min(8.0)));
            }
        }
    }
}

/// The family, weight, spacing, capitals and figures of a text, in the room its layout kept: what
/// makes it wider makes it smaller.
fn letters(p: &mut Prim, id: &Identity) {
    let Prim::Text {
        text,
        size,
        weight,
        font,
        ..
    } = p
    else {
        return;
    };
    let part = if font.value { "values" } else { "names" };
    let family = id.text(part, "family");
    if font.family.is_empty() && !family.is_empty() {
        font.family = family.to_string();
    }
    if let Some(w) = id.num(part, "weight").filter(|_| !font.own) {
        // a name that is heavier than the others stays so
        let w = w.round() as u16;
        *weight = if font.value { w } else { w.max(*weight) };
    }
    if !font.value && id.flag("names", "capitals") {
        let up = text.to_uppercase();
        if up != *text {
            *text = up;
            *size = r2(*size * CAPITALS);
        }
    }
    if let Some(s) = id.num(part, "spacing").filter(|s| *s != 0.0) {
        let n = width_units(text) as f64;
        let wide = n * *size * 0.55;
        if s > 0.0 && wide > 0.0 {
            *size = r2(*size * wide / (wide + n * s));
        }
        font.spacing = s;
    }
    font.figures = figures(id.text("values", "figures"));
}

/// The width the layouts give a letter, in parts of the text's size.
const EM: f64 = 0.55;

/// The width of a letter of font `family` (its CSS list) at `weight`, in parts of the text's size:
/// monospaced, black and round fonts are wider than the layouts take a letter to be.
pub(crate) fn em_of(family: &str, weight: f64) -> f64 {
    let first = family.split(',').next().unwrap_or("").to_lowercase();
    let has = |l: &[&str]| l.iter().any(|w| first.contains(w));
    if first.trim().is_empty() {
        EM
    } else if has(&["extended", "expanded", "ultra"]) {
        0.75
    } else if has(&[
        "mono",
        "consolas",
        "courier",
        "menlo",
        "code",
        "typewriter",
        "lucida",
        "century gothic",
        "rockwell",
        "cooper",
        "segoe print",
    ]) {
        0.61
    } else if has(&[
        "black",
        "heavy",
        "verdana",
        "stencil",
        "copperplate",
        "showcard",
        "algerian",
    ]) {
        0.67
    } else if weight >= 700.0 || has(&["comic", "georgia", "bookman"]) {
        0.6
    } else {
        EM
    }
}

/// The box of an upright text whose letters are `em` wide.
fn box_of(p: &Prim, em: f64) -> Option<[f64; 4]> {
    let Prim::Text {
        x,
        y,
        text,
        size,
        anchor,
        rotate,
        font,
        ..
    } = p
    else {
        return None;
    };
    if *rotate != 0.0 || text.is_empty() {
        return None;
    }
    let wide = width_units(text) as f64 * (size * em + font.spacing).max(0.0);
    let x0 = match *anchor {
        "start" => *x,
        "end" => x - wide,
        _ => x - wide / 2.0,
    };
    Some([x0, y - size / 2.0, x0 + wide, y + size / 2.0])
}

/// Seats the texts in a drawing from `lo` to `hi` by the width of their own fonts, wider than the
/// layout took them to be: those of a line that would touch go back to the room it kept, and none
/// is cut at the edge.
fn seat(prims: &mut [Prim], lo: f64, hi: f64) {
    let of = |p: &Prim| match p {
        Prim::Text { font, weight, .. } => em_of(&font.family, f64::from(*weight)),
        _ => EM,
    };
    let mut lines: BTreeMap<(u64, bool), Vec<(f64, f64, usize)>> = BTreeMap::new();
    for (i, p) in prims.iter().enumerate() {
        if let (Prim::Text { y, font, .. }, Some(b)) = (p, box_of(p, of(p))) {
            let line = lines.entry((y.to_bits(), font.value)).or_default();
            line.push((b[0], b[2], i));
        }
    }
    for l in lines.values_mut() {
        l.sort_by(|a, b| a.0.total_cmp(&b.0));
        if !l.iter().zip(l.iter().skip(1)).any(|(a, b)| a.1 + 3.0 > b.0) {
            continue;
        }
        for (_, _, i) in l {
            if let Some(p) = prims.get_mut(*i) {
                let part = EM / of(p);
                if let Prim::Text { size, .. } = p
                    && part < 1.0
                {
                    *size = r2(*size * part);
                }
            }
        }
    }
    for p in prims {
        let em = of(p);
        let Some([x0, _, x1, _]) = box_of(p, em).filter(|_| em > EM) else {
            continue;
        };
        if x0 >= lo && x1 <= hi {
            continue;
        }
        if let Prim::Text { x, size, anchor, .. } = p {
            let room = match *anchor {
                "start" => hi - *x,
                "end" => *x - lo,
                _ => hi - lo,
            };
            let wide = x1 - x0;
            // (one that starts past the edge is the layout's own)
            if room <= 0.0 {
                continue;
            }
            if wide > room {
                *size = r2(*size * (room / wide).max(EM / em));
            }
            if *anchor == "middle" {
                let half = wide.min(hi - lo) / 2.0;
                *x = r2(x.min(hi - half).max(lo + half));
            }
        }
    }
}

fn figures(v: &str) -> &'static str {
    match v {
        "old" => "old",
        "lining" => "lining",
        _ => "",
    }
}

// ---------------------------------------------------------------------------------------------
// Around the drawing
// ---------------------------------------------------------------------------------------------

/// The least height left to a drawing under a title of its own.
const LEAST: f64 = 60.0;

/// What is drawn around a visual's drawing, and the box (x, y, w, h) left for it.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub prims: Vec<Prim>,
    pub left: [f64; 4],
    /// Where the title stands, when it has one (x, y, w, h).
    pub title: Option<[f64; 4]>,
    /// The title is drawn over the drawing.
    pub over: bool,
    /// The title was given less room than asked, or none.
    pub lost: bool,
}

/// A visual's own title and what stands under it, as they are written.
struct Titled {
    text: String,
    /// The line under it and its ink.
    under: String,
    pale: String,
    size: f64,
    spacing: f64,
    weight: u16,
    /// A letter's width in text sizes: a title is not cut by its last letters; that of the line under it.
    em: f64,
    plain: f64,
    ink: String,
    family: String,
    align: Option<f64>,
}

/// The least size of a title.
const TITLE_LEAST: f64 = 12.0;
/// From one line of a title to the next, in text sizes.
const TITLE_LINE: f64 = 1.2;

/// The space between the letters of a title of `asked` pixels, `spacing` then, when it is written at `size`.
fn spacing_at(spacing: f64, size: f64, asked: f64) -> f64 {
    if size < asked {
        r2(spacing * size / asked)
    } else {
        spacing
    }
}

/// Most lines under a title.
const UNDER: usize = 3;

/// `text` on lines at most `room` wide, broken between its words; `None` when a word is wider, which is
/// cut instead when it is `forced`.
fn broken(text: &str, wide: &dyn Fn(&str) -> f64, room: f64, forced: bool) -> Option<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for (gap, word) in crate::breaks::words(text) {
        let mut word = word.to_string();
        if wide(&word) > room {
            if !forced {
                return None;
            }
            word = cut(&word, wide, room);
        }
        match out.last_mut() {
            Some(l) if wide(&format!("{l}{gap}{word}")) <= room => {
                l.push_str(gap);
                l.push_str(&word);
            }
            _ => out.push(word),
        }
    }
    Some(out)
}

/// `s` cut with an ellipsis to `room`.
fn cut(s: &str, wide: &dyn Fn(&str) -> f64, room: f64) -> String {
    let n = (room / wide("n").max(0.1) + 0.05).floor().clamp(1.0, 1000.0) as usize;
    clip_to(s, n)
}

/// The first `most` of the lines `l`, the last one cut when more are left out.
fn shortened(mut l: Vec<String>, most: usize, wide: &dyn Fn(&str) -> f64, room: f64) -> Vec<String> {
    if l.len() > most {
        let rest = l.split_off(most.saturating_sub(1)).join(" ");
        l.push(cut(&rest, wide, room));
    }
    l
}

impl Titled {
    fn of(id: &Identity, k: &Look, said: String, (a, b): (&str, &str)) -> Titled {
        let capitals = id.flag("title", "capitals");
        let weight = id.num("title", "weight").unwrap_or(700.0).round() as u16;
        let size = id.num("title", "size").unwrap_or(20.0);
        let family = id.text("title", "family").to_string();
        let any = if capitals { 0.68 } else { 0.58 } * if weight >= 800 { 1.15 } else { 1.0 };
        Titled {
            text: if capitals { said.to_uppercase() } else { said },
            under: id.text("title", "subtitle").trim().to_string(),
            pale: reads(k, &k.text, a, b),
            size,
            spacing: id.num("title", "spacing").unwrap_or(0.0),
            weight,
            // a monospaced font's letters are wider than most: its title is measured with them
            em: f64::max(any, em_of(&family, 400.0)),
            plain: em_of(&family, 400.0),
            ink: reads(k, &id.color("title", "color", &k.label), a, b),
            family,
            align: k.zones.as_ref().and_then(|z| crate::zones::along(z, "titleZone")),
        }
    }

    fn wide(&self, s: &str, size: f64) -> f64 {
        width_units(s) as f64 * (size * self.em + self.spaced(size).max(0.0))
    }

    /// The space between the letters at `size`: a title written smaller than asked has them as much closer or wider apart.
    fn spaced(&self, size: f64) -> f64 {
        spacing_at(self.spacing, size, self.size)
    }

    /// The text on lines at most `room` wide at `size`, broken between its words; `None` when a word is
    /// wider, which is cut instead when it is `forced`.
    fn lines(&self, size: f64, room: f64, forced: bool) -> Option<Vec<String>> {
        broken(&self.text, &|s| self.wide(s, size), room, forced)
    }

    /// The title's size on one line `wide` pixels wide.
    fn alone(&self, wide: f64) -> f64 {
        let n = width_units(&self.text) as f64;
        r2(self
            .size
            .min(wide / (n * (self.em + self.spacing.max(0.0) / self.size)))
            .max(TITLE_LEAST))
    }

    /// The size of the line under a title written at `size`.
    fn small(size: f64) -> f64 {
        r2((size * 0.6).clamp(11.0, 24.0))
    }

    /// The lines under the title in `room` pixels, at size `small`.
    fn below(&self, room: f64, small: f64) -> Vec<String> {
        let wide = |s: &str| width_units(s) as f64 * small * self.plain;
        let l = broken(&self.under, &wide, room, true).unwrap_or_default();
        shortened(l, UNDER, &wide, room)
    }

    /// The height they take.
    fn sub(&self, room: f64, small: f64) -> f64 {
        match self.below(room, small).len() {
            0 => 0.0,
            n => n as f64 * small * TITLE_LINE + 2.0,
        }
    }

    /// The height the title takes by itself in `wide` pixels: one line at its size, smaller when it has
    /// no room for it.
    fn high(&self, wide: f64) -> f64 {
        let size = self.alone(wide);
        size * TITLE_LINE + self.sub(wide, Titled::small(size))
    }

    /// Writes it in `b`, as large as its size and the box let it be, on several lines when they hold a
    /// larger one; in a `column` it is aligned along the box's height. Whether it is there whole.
    fn push(&self, out: &mut Vec<Prim>, b: [f64; 4], rtl: bool, column: bool) -> bool {
        let room = b[2];
        let mut small = Titled::small(self.size);
        // the line under it gets smaller with the title, and leaves it that much more room
        let (sub, high, size, lines) = loop {
            let mut sub = self.sub(room, small);
            if sub + TITLE_LEAST * TITLE_LINE > b[3] {
                sub = 0.0;
            }
            let high = b[3] - sub;
            if high < TITLE_LEAST || room < TITLE_LEAST {
                return false;
            }
            let mut size = self.size.max(TITLE_LEAST);
            let mut lines = None;
            while size >= TITLE_LEAST {
                let l = self.lines(size, room, false);
                if let Some(l) = l.filter(|l| l.len() as f64 * size * TITLE_LINE <= high + 0.01) {
                    lines = Some(l);
                    break;
                }
                size = if size > TITLE_LEAST {
                    (size - 1.0).max(TITLE_LEAST)
                } else {
                    0.0
                };
            }
            let most = Titled::small(size);
            if small <= most {
                break (sub, high, size, lines);
            }
            small = most.max(r2(small - 1.0));
        };
        let whole = lines.is_some();
        let size = if whole { r2(size) } else { TITLE_LEAST };
        let lines = lines.unwrap_or_else(|| {
            let l = self.lines(TITLE_LEAST, room, true).unwrap_or_default();
            let most = (high / (TITLE_LEAST * TITLE_LINE) + 0.01).floor().max(1.0) as usize;
            shortened(l, most, &|s| self.wide(s, TITLE_LEAST), room)
        });
        let step = size * TITLE_LINE;
        let used = lines.len() as f64 * step + sub;
        let align = self.align.unwrap_or(0.0);
        let (across, down) = if column { (0.0, align) } else { (align, 0.5) };
        let (x, anchor) = if across == 0.5 {
            (b[0] + b[2] / 2.0, "middle")
        } else if (across == 0.0) != rtl {
            (b[0], "start")
        } else {
            (b[0] + b[2], "end")
        };
        let mut y = b[1] + (b[3] - used) * down;
        for l in lines {
            let mut p = text_w(x, y + step / 2.0, l, size, &self.ink, anchor, 0.0, self.weight);
            if let Prim::Text { font, .. } = &mut p {
                font.family.clone_from(&self.family);
                font.spacing = self.spaced(size);
            }
            out.push(p);
            y += step;
        }
        if sub > 0.0 {
            y += 2.0;
            for l in self.below(room, small) {
                let cy = y + small * TITLE_LINE / 2.0;
                let mut p = text_w(x, cy, l, small, &self.pale, anchor, 0.0, 400);
                if let Prim::Text { font, .. } = &mut p {
                    font.family.clone_from(&self.family);
                }
                out.push(p);
                y += small * TITLE_LINE;
            }
        }
        whole && (sub > 0.0 || self.under.is_empty())
    }
}

/// The ground, the rule and the visual's own title (`title`: the automatic one) in a visual `w` by
/// `h`, read from right to left when `rtl`; `None` when the identity has none of them.
pub fn frame_of(k: &Look, title: &str, w: f64, h: f64, rtl: bool) -> Option<Frame> {
    let none = Identity::default();
    let id = k.id.as_deref().unwrap_or(&none);
    let zone = k.zones.as_deref().filter(|z| z.sets("titleZone"));
    let ground = id.color("ground", "color", "");
    let grain = id.flag("ground", "grain");
    let pic = Pic::of(id, "ground", id.text("ground", "image"), &k.label, "");
    let motifs = crate::motif::of_ground(k);
    let plate = if pic.is_some() {
        k.surface.clone()
    } else {
        String::new()
    };
    // a card of its own: what its shadow takes on each side is left around it
    let edge = id.num("ground", "edgeWidth").unwrap_or(0.0);
    let hard = id.text("ground", "shadow") == "hard";
    let reach = if hard || id.text("ground", "shadow") == "soft" {
        id.num("ground", "shadowSize")
            .unwrap_or(8.0)
            .min(w / 12.0)
            .min(h / 12.0)
    } else {
        0.0
    };
    let off = if hard { 0.0 } else { reach };
    let (w, h) = (w - off - reach, h - off - reach);
    let rule = id.num("ground", "rule").unwrap_or(0.0);
    let margin = id
        .num("ground", "margin")
        .unwrap_or(0.0)
        .min(w / 6.0)
        .min(h / 6.0);
    let said = if id.flag("title", "show") {
        id.color("title", "text", title).trim().to_string()
    } else {
        String::new()
    };
    if w < 24.0
        || h < 24.0
        || (ground.is_empty()
            && edge <= 0.0
            && pic.is_none()
            && motifs.is_none()
            && !grain
            && rule <= 0.0
            && margin <= 0.0
            && said.is_empty())
    {
        return None;
    }
    let mut out = Vec::new();
    let rect = |x: f64, y: f64, w: f64, h: f64, fill: &str, opacity: f64, deco: Deco| Prim::Rect {
        x: r2(x),
        y: r2(y),
        w: r2(w),
        h: r2(h),
        fill: fill.to_string(),
        opacity,
        deco,
    };
    let to = id.color("ground", "to", &ground);
    let corner = r2(id
        .num("ground", "corner")
        .unwrap_or(0.0)
        .min(w / 2.0)
        .min(h / 2.0));
    if !ground.is_empty() || edge > 0.0 {
        let mut d = Deco {
            rx: corner,
            ..Deco::default()
        };
        if to != ground {
            d.grad.clone_from(&ground);
            if id.text("ground", "turn") == "right" {
                d.worn.get_or_insert_default().turned = true;
            }
        }
        if reach > 0.0 && !ground.is_empty() {
            d.worn.get_or_insert_default().cast = Some(Cast {
                x: if hard { r2(reach) } else { 0.0 },
                y: r2(if hard { reach } else { reach / 3.0 }),
                blur: if hard { 0.0 } else { r2(reach) },
                color: id.color("ground", "shadowColor", if hard { &k.label } else { "#101828" }),
                opacity: if hard { 1.0 } else { 0.16 },
            });
        }
        if edge > 0.0 {
            d.stroke = id.color("ground", "edgeColor", &k.label);
            d.sw = edge;
        }
        let (fill, seen) = if ground.is_empty() {
            (&k.back, 0.0)
        } else {
            (&to, 1.0)
        };
        let i = edge / 2.0;
        out.push(rect(i, i, w - edge, h - edge, fill, seen, d));
    }
    if let Some(pic) = pic {
        let mut d = Deco {
            rx: corner,
            ..Deco::default()
        };
        d.worn.get_or_insert_default().pic = Some(Box::new(Pic {
            from: Some([0.0, 0.0, r2(w), r2(h)]),
            ..pic
        }));
        let i = edge;
        out.push(rect(i, i, w - 2.0 * edge, h - 2.0 * edge, &k.back, 1.0, d));
    }
    // the motif is under the title and over the ground
    let under = out.len();
    if grain {
        let mut d = Deco {
            rx: corner,
            ..Deco::default()
        };
        d.worn.get_or_insert_default().pat = Some(Pat {
            n: GRAIN,
            step: 64.0,
            ink: k.label.to_string(),
            back: String::new(),
        });
        out.push(rect(0.0, 0.0, w, h, &k.label, 0.16, d));
    }
    let mut top = margin;
    if rule > 0.0 {
        let c = id.color("ground", "ruleColor", &k.label);
        out.push(rect(
            margin,
            top,
            w - 2.0 * margin,
            rule,
            &c,
            1.0,
            Deco::default(),
        ));
        top += rule + 8.0;
    }
    let mut left = [margin, top, w - 2.0 * margin, h - top - margin];
    let (mut title, mut over, mut lost) = (None, false, false);
    if !said.is_empty() && (zone.is_some() || id.get("title", "subtitle").is_some()) {
        let (a, b) = if ground.is_empty() {
            (&k.back, &k.back)
        } else {
            (&ground, &to)
        };
        let t = Titled::of(id, k, said, (a, b));
        let z = zone.unwrap_or(&none);
        let placed = crate::zones::title(z, left, (w, h), rtl, &|wide| t.high(wide));
        over = placed.over;
        lost = placed.lost || !t.push(&mut out, placed.zone, rtl, placed.column);
        if !lost || placed.zone[3] > 0.0 {
            title = Some(placed.zone);
            left = placed.left;
        }
    } else if !said.is_empty() {
        let capitals = id.flag("title", "capitals");
        let s = if capitals { said.to_uppercase() } else { said };
        let spacing = id.num("title", "spacing").unwrap_or(0.0);
        let open = spacing.max(0.0);
        // a letter's width: a title is not cut by its last letters
        let weight = id.num("title", "weight").unwrap_or(700.0).round() as u16;
        let any = if capitals { 0.68 } else { 0.58 } * if weight >= 800 { 1.15 } else { 1.0 };
        // a monospaced font's letters are wider than most: its title is measured with them
        let em = f64::max(any, em_of(id.text("title", "family"), 400.0));
        let room = w - 2.0 * margin - 4.0;
        let n = width_units(&s) as f64;
        let asked = id.num("title", "size").unwrap_or(20.0);
        let size = r2(asked.min(room / (n * (em + open / asked))).max(12.0));
        // (written smaller than asked, its letters are as much closer or wider apart)
        let spacing = spacing_at(spacing, size, asked);
        let open = spacing.max(0.0);
        let high = size * 1.2;
        if h - top - high - 6.0 - margin >= LEAST {
            let most = (room / (size * em + open) + 0.05).floor().max(1.0) as usize;
            let (a, b) = if ground.is_empty() {
                (&k.back, &k.back)
            } else {
                (&ground, &to)
            };
            let mut p = text_w(
                if rtl { w - margin - 2.0 } else { margin + 2.0 },
                top + high / 2.0,
                clip_to(&s, most),
                size,
                &reads(k, &id.color("title", "color", &k.label), a, b),
                if rtl { "end" } else { "start" },
                0.0,
                weight,
            );
            if let Prim::Text { font, .. } = &mut p {
                font.family = id.text("title", "family").to_string();
                font.spacing = spacing;
            }
            out.push(p);
            title = Some([margin, top, w - 2.0 * margin, high]);
            top += high + 6.0;
            left = [margin, top, w - 2.0 * margin, h - top - margin];
        } else {
            lost = true;
        }
    }
    if !plate.is_empty() {
        for p in &mut out {
            if let Prim::Text { font, .. } = p {
                font.plate.clone_from(&plate);
            }
        }
    }
    if let Some(m) = &motifs {
        let (a, b) = crate::motif::ground_of(k);
        let chart = id.text("ground", "motifWhere") == "chart";
        let at = if chart {
            left
        } else {
            [edge, edge, w - 2.0 * edge, h - 2.0 * edge]
        };
        if !chart {
            for p in &mut out {
                if let Prim::Text { font, fill, .. } = p {
                    font.plate = m.plate(k, fill, (&a, &b)).unwrap_or_default();
                }
            }
        }
        if let Some(pic) = m.ground(k, &a, &b, at) {
            let mut d = Deco {
                rx: if chart { 0.0 } else { corner },
                ..Deco::default()
            };
            d.worn.get_or_insert_default().pic = Some(Box::new(pic));
            out.insert(under, rect(at[0], at[1], at[2], at[3], &k.back, 1.0, d));
        }
    }
    if off > 0.0 {
        for p in &mut out {
            match p {
                Prim::Rect { x, y, .. } | Prim::Text { x, y, .. } => {
                    *x = r2(*x + off);
                    *y = r2(*y + off);
                }
                _ => {}
            }
            if let Some((_, _, d)) = parts(p)
                && let Some(b) = d.worn.as_mut().and_then(|w| w.pic.as_mut()?.from.as_mut())
            {
                (b[0], b[1]) = (r2(b[0] + off), r2(b[1] + off));
            }
        }
    }
    Some(Frame {
        prims: out,
        left: [r2(left[0] + off), r2(left[1] + off), r2(left[2]), r2(left[3])],
        title: title.map(|t| [r2(t[0] + off), r2(t[1] + off), r2(t[2]), r2(t[3])]),
        over,
        lost,
    })
}

/// The identity of visual `v` in the snapshot; its zones and its icons alone in high contrast, which wins over the
/// rest.
pub(crate) fn of_visual(v: &Value) -> Option<Value> {
    let i = v.get("identity").and_then(Value::as_object)?;
    if !high_contrast_on() {
        return Some(Value::Object(i.clone()));
    }
    let zones: Map<String, Value> = i
        .iter()
        .filter(|(s, _)| ZONES.contains(&s.as_str()) || *s == crate::value_icons::SECTION)
        .map(|(s, v)| (s.clone(), v.clone()))
        .collect();
    (!zones.is_empty()).then_some(Value::Object(zones))
}

/// Draws one of BIcraft's visuals with `draw` inside what its identity draws around it.
pub(crate) fn within(
    cv: &mut Canvas,
    v: &Value,
    b: Bx,
    ctx: &Ctx<'_>,
    draw: impl Fn(&mut Canvas, Bx) -> Result<Option<String>, String>,
) -> Result<Option<String>, String> {
    let name = v.get("name").and_then(Value::as_str).unwrap_or("");
    let asked = ctx.zones_of.iter().any(|n| n == name);
    let whole = [0.0, 0.0, f64::from(b.w), f64::from(b.h)];
    // where its zones stand, for the reader who lays them out: those drawn, or, without one set, those a
    // layout by zones would give, which is not drawn
    let tell = |cv: &mut Canvas, f: Option<&Frame>, area: Option<[f64; 4]>, rtl: bool| {
        if !asked {
            return;
        }
        let mut z = cv.zones.take();
        if z.is_none()
            && let Some(mut scratch) = cv.layer(0.0, 0.0, b.w, b.h)
        {
            ctx.area.set(area);
            ctx.probe.set(true);
            let _ = draw(&mut scratch, b);
            ctx.probe.set(false);
            ctx.area.set(None);
            z = scratch.zones.take();
        }
        let mut z = z.unwrap_or_default();
        z.visual = name.to_string();
        z.whole = whole;
        z.turned = rtl;
        z.title = f.and_then(|f| f.title);
        if f.is_some_and(|f| f.lost) {
            z.lost.push("title");
        }
        cv.told_zones.push(z);
    };
    let framed = of_visual(v).map(|_| {
        let options = ["bicraft_visual", "chart_pack"]
            .iter()
            .find_map(|k| v.get(*k)?.get("options"));
        let theme = crate::spec::theme_value(v, ctx);
        let (k, direction) = if let Some(s) = v.get("spec").and_then(|s| s.get("style")) {
            (Look::of(Some(s), Some(&theme)), s.get("direction"))
        } else if v.get("chart_pack").is_some_and(Value::is_object) {
            let o = options.cloned().unwrap_or_default();
            (
                Look::flat(&o, Some(&theme)),
                options.and_then(|o| o.get("styleDirection")),
            )
        } else {
            let s = options.and_then(|o| o.get("style"));
            (Look::of(s, Some(&theme)), s.and_then(|s| s.get("direction")))
        };
        let rtl =
            crate::reads_rtl(v) || crate::direction::turned(direction.and_then(Value::as_str), &ctx.locale);
        let title = crate::data::auto_title(v, &ctx.loc);
        let f = frame_of(&k, &title, f64::from(b.w), f64::from(b.h), rtl);
        (f, crate::zones::inside(&k), rtl)
    });
    let Some((Some(f), zoned, rtl)) = framed else {
        let note = draw(cv, b)?;
        let rtl = crate::direction::drawn_turned(v, &ctx.locale);
        tell(cv, None, None, rtl);
        return Ok(note);
    };
    let paint = |cv: &mut Canvas| crate::spec::draw_with(cv, &f.prims, ctx, &|_| 1.0);
    if !f.over {
        paint(cv);
    }
    let [x, y, w, h] = f.left;
    // its zones are parts of the whole visual: the layouts take their room themselves, from left to
    // right before they are turned
    let area = [if rtl { whole[2] - x - w } else { x }, y, w, h];
    let note = if zoned {
        ctx.area.set(Some(area));
        let note = draw(cv, b);
        ctx.area.set(None);
        note?
    } else {
        let [x, y, w, h] = f.left.map(|n| n as f32);
        let Some(mut inner) = cv.layer(x, y, w.max(1.0), h.max(1.0)) else {
            return Ok(None);
        };
        let note = draw(&mut inner, Bx { w, h })?;
        cv.draw(&inner, x, y, 1.0);
        note
    };
    if f.over {
        paint(cv);
    }
    tell(cv, Some(&f), Some(area), rtl);
    Ok(note)
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
