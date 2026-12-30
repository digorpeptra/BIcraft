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
use crate::spec::{Deco, Prim, r2};

/// What a setting holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Color,
    /// A number between two bounds: one outside is brought to the nearer.
    Number(f64, f64),
    Flag,
    Text,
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
pub const SECTIONS: [(&str, &str); 8] = [
    ("bars", "Bars"),
    ("fills", "Fill"),
    ("edges", "Outline and shadow"),
    ("title", "Title"),
    ("values", "All values"),
    ("names", "All names"),
    ("ground", "Background and lines"),
    ("accent", "What stands out"),
];

const TURN: Kind = Kind::Choice(&[("down", "Downwards"), ("right", "To the right")]);
const STYLE: Kind = Kind::Choice(&[("solid", "Solid"), ("dashed", "Dashed"), ("dotted", "Dotted")]);
const WEIGHT: Kind = Kind::Number(100.0, 900.0);
const SPACING: Kind = Kind::Number(-3.0, 20.0);
const SIZE: Kind = Kind::Number(6.0, 60.0);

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
        ]),
        "Fill",
    ),
    key("fills", "color1", Kind::Color, "Color 1"),
    key("fills", "color2", Kind::Color, "Color 2"),
    key("fills", "color3", Kind::Color, "Color 3"),
    key("fills", "color4", Kind::Color, "Color 4"),
    key("fills", "to", Kind::Color, "Gradient to"),
    key("fills", "turn", TURN, "Gradient direction"),
    key("fills", "ink", Kind::Color, "Pattern ink"),
    key("fills", "paper", Kind::Color, "Pattern paper"),
    key("fills", "scale", Kind::Number(50.0, 400.0), "Pattern scale (%)"),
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
];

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
        // cells, points and items, whose colour is their value or their choice
        ("fills", "color1" | "color2" | "color3" | "color4") => true,
        ("fills", _) => !one_of(&["calendar", "card", "slicer", "org"]),
        ("edges", _) => kind != "calendar",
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
        ]),
        _ => true,
    }
}

/// The visuals whose colour that stands out may come from a measure's rule, row by row.
pub const RULED: [&str; 5] = ["bullet", "dumbbell", "waterfall", "mekko", "scatter"];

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
        (!out.is_empty()).then(|| Arc::new(Identity(out)))
    }

    /// The settings as JSON.
    pub fn json(&self) -> Value {
        Value::Object(self.0.clone())
    }

    /// Whether it has a ground of its own colour.
    pub(crate) fn has_ground(&self) -> bool {
        self.get("ground", "color").is_some()
    }

    fn get(&self, section: &str, key: &str) -> Option<&Value> {
        self.0.get(section)?.get(key)
    }

    fn text(&self, section: &str, key: &str) -> &str {
        self.get(section, key).and_then(Value::as_str).unwrap_or("")
    }

    fn color(&self, section: &str, key: &str, def: &str) -> String {
        match self.text(section, key) {
            "" => def.to_string(),
            c => c.to_string(),
        }
    }

    fn num(&self, section: &str, key: &str) -> Option<f64> {
        self.get(section, key).and_then(Value::as_f64)
    }

    fn flag(&self, section: &str, key: &str) -> bool {
        self.get(section, key).and_then(Value::as_bool) == Some(true)
    }
}

/// The contrast a text keeps on its ground.
const READ: f64 = 4.5;

/// Ink `c` where it reads on the ground from `a` to `b`, else black or white.
fn reads(k: &Look, c: &str, a: &str, b: &str) -> String {
    if contrast(c, a).min(contrast(c, b)) >= READ {
        c.to_string()
    } else {
        k.on(a, b)
    }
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
    for (c, key) in k.palette.iter_mut().zip(["color1", "color2", "color3", "color4"]) {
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
    /// A translucent shape.
    Area,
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
            Mark::Bar(_) | Mark::Block | Mark::Tile | Mark::Area | Mark::Swatch
        )
    }

    fn shadowed(self) -> bool {
        matches!(self, Mark::Bar(_) | Mark::Block | Mark::Tile | Mark::Plate)
    }

    fn colored(self) -> bool {
        !matches!(self, Mark::None | Mark::Swatch | Mark::Value)
    }

    /// Its name in the TypeScript ("" for none).
    pub fn name(self) -> &'static str {
        match self {
            Mark::None => "",
            Mark::Bar(_) => "bar",
            Mark::Block => "block",
            Mark::Tile => "tile",
            Mark::Area => "area",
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

    fn opacity(&self) -> f64 {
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
    for r in &mut rows {
        r.prims.retain(|i| {
            prims
                .get(*i)
                .is_some_and(|p| p.mark().colored() && p.opacity() > 0.0)
        });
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

/// Dresses the primitives of a finished layout in the identity of `k` (nothing without one).
pub(crate) fn dress(prims: &mut [Prim], k: &Look) {
    let Some(id) = k.id.clone() else { return };
    for p in prims.iter_mut() {
        shape(p, &id);
    }
    if !k.pills {
        place(prims, &id);
    }
    apart(prims);
    let shadowed = |p: &Prim| p.mark().shadowed() && matches!(p, Prim::Rect { .. }) && p.opacity() > 0.0;
    let cast = prims.iter().filter(|p| shadowed(p)).count() <= MAX_CASTS;
    for p in prims {
        match p {
            Prim::Text { .. } => letters(p, &id),
            Prim::Line { .. } => axis_line(p, &id, k),
            _ if p.mark() != Mark::None && p.opacity() > 0.0 => {
                let least = match p {
                    Prim::Rect { w, h, .. } => w.min(*h),
                    _ => 0.0,
                };
                fill(p, &id, k);
                edge(p, &id, k);
                if cast
                    && shadowed(p)
                    && let Some(c) = cast_of(&id, k, least)
                    && let Some((_, _, d)) = parts(p)
                {
                    d.worn.get_or_insert_default().cast = Some(c);
                    d.shadow = 0.0;
                }
            }
            _ => {}
        }
    }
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

/// The free end of a bar. It never says more than the value: a slanted end crosses the value at its
/// middle and leans by the bar's length at most, a round one stops at it.
fn shape(p: &mut Prim, id: &Identity) {
    let Some(end) = end_of(id) else { return };
    let Prim::Rect {
        x,
        y,
        w,
        h,
        opacity,
        deco,
        ..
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
            // an end at the visual's edge leans by what is left
            let room = match deco.sq {
                "b" => 2.0 * (*y - 1.0).max(0.0),
                "r" => 2.0 * (*x - 1.0).max(0.0),
                _ => f64::INFINITY,
            };
            deco.rx = 0.0;
            let s = r2(size.min(most).min(room));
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
fn fill(p: &mut Prim, id: &Identity, k: &Look) {
    let kind = id.text("fills", "kind");
    let mark = p.mark();
    let Some((fill, opacity, deco)) = parts(p) else {
        return;
    };
    if matches!(kind, "" | "plain") || deco.lit || !mark.filled() {
        return;
    }
    let first = *fill == k.lead;
    if kind == "gradient" {
        let to = mix(fill, &k.surface, 0.55);
        let to = if first { id.color("fills", "to", &to) } else { to };
        deco.grad = std::mem::replace(fill, to);
        if id.text("fills", "turn") == "right" {
            deco.worn.get_or_insert_default().turned = true;
        }
        return;
    }
    let (n, step) = match kind {
        "hatched" => (1, 7.0),
        "dotted" => (6, 8.0),
        "lines" => (3, 6.0),
        _ => (8, 8.0),
    };
    // a shape that lets others be seen keeps doing so
    let clear = mark == Mark::Area;
    let scale =
        id.num("fills", "scale").unwrap_or(100.0) / 100.0 * if mark == Mark::Swatch { 0.6 } else { 1.0 };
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

/// A mark's outline, inside the mark so that its end stays at its value; a pattern without one has a
/// thin line of its ink.
fn edge(p: &mut Prim, id: &Identity, k: &Look) {
    let mark = p.mark();
    let least = match p {
        Prim::Circle { r, .. } => *r,
        Prim::Rect { w, h, .. } => w.min(*h),
        _ => f64::INFINITY,
    };
    let set = id.num("edges", "width");
    let Some((_, _, deco)) = parts(p) else { return };
    let pat = deco.worn.as_ref().and_then(|w| w.pat.as_ref());
    if deco.own || (set.is_none() && pat.is_none()) {
        return;
    }
    let width = set.unwrap_or(1.0);
    let small = matches!(mark, Mark::Swatch | Mark::Dot);
    let width = r2(if small { width.min(1.5) } else { width }.min(least / 3.0));
    if width <= 0.0 {
        if mark != Mark::Dot {
            deco.stroke.clear();
        }
        return;
    }
    deco.stroke = match (set, pat) {
        (None, Some(p)) => p.ink.clone(),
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

/// The shadow of a mark whose smaller side is `least`: it reaches no further than half of that.
fn cast_of(id: &Identity, k: &Look, least: f64) -> Option<Cast> {
    let hard = match id.text("edges", "shadow") {
        "hard" => true,
        "soft" => false,
        _ => return None,
    };
    let num = |key: &str, h: f64, s: f64| id.num("edges", key).unwrap_or(if hard { h } else { s });
    let (x, y) = (num("shadowX", 4.0, 0.0), num("shadowY", 4.0, 3.0));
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
/// across the end, and the bar has the room; else clear of a slanted end.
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
                    let lean = deco.worn.as_ref().map_or(0.0, |w| w.slant) / 2.0;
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
    for t in prims {
        let Prim::Text {
            x: tx,
            y: ty,
            text,
            size,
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
        let size = *size;
        let wide = width_units(text) as f64 * size * 0.55;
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
            if !over || !(-deep..=14.0).contains(&gap) {
                continue;
            }
            let pad = 6.0 + round * w.min(*h);
            let small = if upright {
                *h < size + 2.0 * pad || *w < wide + 4.0
            } else {
                *w < wide + 2.0 * pad || *h < size + 2.0
            };
            if small || !(asked || gap < -1.0) {
                match *side {
                    "b" => *ty = r2((*ty - lean).max(ty.min(size / 2.0 + 1.0))),
                    "t" => *ty = r2(*ty + lean),
                    "l" => *tx = r2(*tx + lean),
                    _ => *tx = r2(*tx - lean),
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
}

/// The ground, the rule and the visual's own title (`title`: the automatic one) in a visual `w` by
/// `h`, read from right to left when `rtl`; `None` when the identity has none of them.
pub fn frame_of(k: &Look, title: &str, w: f64, h: f64, rtl: bool) -> Option<Frame> {
    let id = k.id.as_ref()?;
    let ground = id.color("ground", "color", "");
    let grain = id.flag("ground", "grain");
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
        || (ground.is_empty() && edge <= 0.0 && !grain && rule <= 0.0 && margin <= 0.0 && said.is_empty())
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
    if !said.is_empty() {
        let capitals = id.flag("title", "capitals");
        let s = if capitals { said.to_uppercase() } else { said };
        let spacing = id.num("title", "spacing").unwrap_or(0.0);
        let open = spacing.max(0.0);
        // a letter's width: a title is not cut by its last letters
        let weight = id.num("title", "weight").unwrap_or(700.0).round() as u16;
        let em = if capitals { 0.68 } else { 0.58 } * if weight >= 800 { 1.15 } else { 1.0 };
        let room = w - 2.0 * margin - 4.0;
        let n = width_units(&s) as f64;
        let size = r2(id
            .num("title", "size")
            .unwrap_or(20.0)
            .min((room - n * open) / (n * em))
            .max(12.0));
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
            top += high + 6.0;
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
        }
    }
    Some(Frame {
        prims: out,
        left: [
            r2(margin + off),
            r2(top + off),
            r2(w - 2.0 * margin),
            r2(h - top - margin),
        ],
    })
}

/// The identity of visual `v` in the snapshot; none in high contrast, which wins over it.
pub(crate) fn of_visual(v: &Value) -> Option<&Value> {
    v.get("identity").filter(|i| i.is_object() && !high_contrast_on())
}

/// Draws one of BIcraft's visuals with `draw` inside what its identity draws around it.
pub(crate) fn within(
    cv: &mut Canvas,
    v: &Value,
    b: Bx,
    ctx: &Ctx<'_>,
    draw: impl FnOnce(&mut Canvas, Bx) -> Result<Option<String>, String>,
) -> Result<Option<String>, String> {
    let framed = of_visual(v).and_then(|_| {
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
        frame_of(&k, &title, f64::from(b.w), f64::from(b.h), rtl)
    });
    let Some(f) = framed else {
        return draw(cv, b);
    };
    crate::spec::draw_with(cv, &f.prims, ctx, &|_| 1.0);
    let [x, y, w, h] = f.left.map(|n| n as f32);
    let Some(mut inner) = cv.layer(x, y, w.max(1.0), h.max(1.0)) else {
        return Ok(None);
    };
    let note = draw(&mut inner, Bx { w, h })?;
    cv.draw(&inner, x, y, 1.0);
    Ok(note)
}

#[cfg(test)]
#[path = "identity_tests.rs"]
mod tests;
