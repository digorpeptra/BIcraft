//! BIcraft's own chart visuals (ROADMAP M12.3, docs/formats/bicraft-visuals.md): custom visuals
//! whose TypeScript BIcraft carries (`bvis/`), built into `.pbiviz` packages by its own bundler
//! with the shared visual runtime (`crate::visual_runtime`), and drawn the same by BIcraft's
//! renderer (`bicraft_render::bvis`). Each visual is a [`Def`]: its guid, data roles, format
//! options and sources. `visual.set_bicraft_visual` embeds a visual's package in the report
//! when it is missing or older, turns a visual into it (its fields moved to the visual's roles)
//! and sets its options; the snapshot carries `bicraft_visual: {kind, options}` so
//! `report.render`, PDF export and the app draw it natively.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use bicraft_report::{FieldBinding, FieldRef, Visual};
use bicraft_scan::pool::Once as _;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::builtin_visuals::Built;
use crate::params::{allow, str_param};
use crate::refs::is_value_field;
use crate::report::{page_at_mut, page_index, parts, visual_index};
use crate::visual_project::{BuiltinProject, Project};

#[path = "bvis_box.rs"]
mod box_plot;
#[path = "bvis_bullet.rs"]
mod bullet;
#[path = "bvis_dumbbell.rs"]
mod dumbbell;
#[path = "bvis_histogram.rs"]
mod histogram;

/// The visuals.
pub const DEFS: &[&Def] = &[&histogram::DEF, &bullet::DEF, &box_plot::DEF, &dumbbell::DEF];

/// A data role.
#[derive(Debug)]
pub struct Role {
    pub name: &'static str,
    /// `Grouping` or `Measure`.
    pub kind: &'static str,
    pub display: &'static str,
    /// Most fields.
    pub max: usize,
}

/// The type of a format option.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PropKind {
    /// A number within the bounds (whole when `int`).
    Num {
        min: f64,
        max: f64,
        int: bool,
    },
    Bool,
    /// A `#RRGGBB` colour (a `fill` property).
    Color,
    /// One of the texts (an `enumeration` property: a drop-down list).
    Enum(&'static [&'static str]),
    /// A text, at most 200 characters.
    Text,
}

/// The Style card's options every visual has (BIcraft's look, docs/formats/visual-look.md),
/// after its own.
pub const STYLE_PROPS: &[Prop] = &[
    Prop {
        object: "style",
        property: "preset",
        kind: PropKind::Enum(&bicraft_render::look::PRESETS),
        display: "Preset",
    },
    Prop {
        object: "style",
        property: "palette",
        kind: PropKind::Enum(&bicraft_render::look::PALETTES),
        display: "Colors",
    },
    Prop {
        object: "style",
        property: "rounded",
        kind: PropKind::Bool,
        display: "Rounded corners",
    },
    Prop {
        object: "style",
        property: "gradient",
        kind: PropKind::Bool,
        display: "Gradient",
    },
    Prop {
        object: "style",
        property: "shadow",
        kind: PropKind::Bool,
        display: "Shadow",
    },
    Prop {
        object: "style",
        property: "animation",
        kind: PropKind::Bool,
        display: "Animation",
    },
    Prop {
        object: "style",
        property: "card",
        kind: PropKind::Bool,
        display: "Card background",
    },
    Prop {
        object: "style",
        property: "pills",
        kind: PropKind::Bool,
        display: "Value chips",
    },
    Prop {
        object: "style",
        property: "direction",
        kind: PropKind::Enum(&bicraft_render::direction::DIRECTIONS),
        display: "Reading direction",
    },
    Prop {
        object: "style",
        property: "focus",
        kind: PropKind::Text,
        display: "Series in color (Bold)",
    },
];

/// The gridlines' width and style and the axis line's colour (the `axis` card).
pub(crate) const GRID_WIDTH: Prop = Prop {
    object: "axis",
    property: "gridWidth",
    kind: PropKind::Num {
        min: 0.5,
        max: 10.0,
        int: false,
    },
    display: "Gridline width",
};
pub(crate) const GRID_STYLE: Prop = Prop {
    object: "axis",
    property: "gridStyle",
    kind: PropKind::Enum(&["solid", "dashed", "dotted"]),
    display: "Gridline style",
};
pub(crate) const AXIS_COLOR: Prop = Prop {
    object: "axis",
    property: "color",
    kind: PropKind::Color,
    display: "Axis line color",
};
/// The plot area's background and its transparency.
pub(crate) const PLOT_COLOR: Prop = Prop {
    object: "plotArea",
    property: "color",
    kind: PropKind::Color,
    display: "Background color",
};
pub(crate) const PLOT_TRANSPARENCY: Prop = Prop {
    object: "plotArea",
    property: "transparency",
    kind: PropKind::Num {
        min: 0.0,
        max: 100.0,
        int: false,
    },
    display: "Background transparency (%)",
};
/// The border of the bars.
pub(crate) const OUTLINE: [Prop; 3] = [
    Prop {
        object: "outline",
        property: "show",
        kind: PropKind::Bool,
        display: "Show",
    },
    Prop {
        object: "outline",
        property: "color",
        kind: PropKind::Color,
        display: "Color",
    },
    Prop {
        object: "outline",
        property: "width",
        kind: PropKind::Num {
            min: 0.5,
            max: 10.0,
            int: false,
        },
        display: "Width",
    },
];

/// The Style card's presets ([`bicraft_render::look::PRESETS`]), palettes
/// ([`bicraft_render::look::PALETTES`]) and reading directions
/// ([`bicraft_render::direction::DIRECTIONS`]) with their display names, as drop-down items.
pub(crate) const PRESET_ITEMS: &[(&str, &str)] =
    &[("modern", "Modern"), ("minimal", "Minimal"), ("bold", "Bold")];
pub(crate) const PALETTE_ITEMS: &[(&str, &str)] = &[("theme", "Report theme"), ("bicraft", "BIcraft colors")];
pub(crate) const DIRECTION_ITEMS: &[(&str, &str)] = &[
    ("ltr", "Left to right"),
    ("rtl", "Right to left"),
    ("auto", "Follow the language"),
];

/// The gridline styles and the legend's places with their display names.
const LINE_ITEMS: &[(&str, &str)] = &[("solid", "Solid"), ("dashed", "Dashed"), ("dotted", "Dotted")];
pub(crate) const PLACE_ITEMS: &[(&str, &str)] = &[
    ("Top", "Top"),
    ("Bottom", "Bottom"),
    ("Left", "Left"),
    ("Right", "Right"),
];
/// Where a legend stands along its side ([`bicraft_render::look::ALIGNS`]).
pub(crate) const ALIGN_ITEMS: &[(&str, &str)] = &[("start", "Start"), ("center", "Center"), ("end", "End")];
pub(crate) const LEGEND_ALIGN: Prop = Prop {
    object: "legend",
    property: "align",
    kind: PropKind::Enum(&bicraft_render::look::ALIGNS),
    display: "Alignment",
};

/// The box plot's shapes and what the dot or the stroke of the last two marks, with their names.
const SHAPE_ITEMS: &[(&str, &str)] = &[
    ("boxes", "Boxes"),
    ("ranges", "Lowest and highest"),
    ("values", "Each value"),
];
const CENTER_ITEMS: &[(&str, &str)] = &[("median", "Median"), ("mean", "Mean")];
/// The order of its boxes, and what the values of a histogram count when they are durations.
const ORDER_ITEMS: &[(&str, &str)] = &[
    ("data", "As in the data"),
    ("highest", "Highest value"),
    ("lowest", "Lowest value"),
];
const TIME_ITEMS: &[(&str, &str)] = &[
    ("none", "None"),
    ("days", "Days"),
    ("hours", "Hours"),
    ("minutes", "Minutes"),
    ("seconds", "Seconds"),
];

/// The display name of a value of a drop-down list.
fn enum_display(v: &str) -> &'static str {
    PRESET_ITEMS
        .iter()
        .chain(PALETTE_ITEMS)
        .chain(DIRECTION_ITEMS)
        .chain(LINE_ITEMS)
        .chain(PLACE_ITEMS)
        .chain(SHAPE_ITEMS)
        .chain(CENTER_ITEMS)
        .chain(ORDER_ITEMS)
        .chain(TIME_ITEMS)
        .chain(ALIGN_ITEMS)
        .find(|(value, _)| *value == v)
        .map_or("", |(_, name)| *name)
}

/// The Spec visual's options over its spec: the left axis's range, the gridlines, the axis line,
/// the legend's place and title, the plot area and the marks' border, under the names, in the
/// order and with the defaults of the chart pack's cards (docs/formats/spec-visual.md "Format
/// pane").
pub(crate) const SPEC_PROPS: &[Prop] = &[
    Prop {
        object: "valueAxis",
        property: "start",
        kind: PropKind::Num {
            min: -1e15,
            max: 1e15,
            int: false,
        },
        display: "Start",
    },
    Prop {
        object: "valueAxis",
        property: "end",
        kind: PropKind::Num {
            min: -1e15,
            max: 1e15,
            int: false,
        },
        display: "End",
    },
    Prop {
        object: "valueAxis",
        property: "gridlineShow",
        kind: PropKind::Bool,
        display: "Gridlines",
    },
    Prop {
        object: "valueAxis",
        property: "gridlineColor",
        kind: PropKind::Color,
        display: "Gridline color",
    },
    Prop {
        object: "valueAxis",
        property: "gridlineThickness",
        ..GRID_WIDTH
    },
    Prop {
        object: "valueAxis",
        property: "gridlineStyle",
        ..GRID_STYLE
    },
    Prop {
        object: "valueAxis",
        property: "axisColor",
        ..AXIS_COLOR
    },
    Prop {
        object: "legend",
        property: "position",
        kind: PropKind::Enum(&["Top", "Bottom", "Left", "Right"]),
        display: "Position",
    },
    LEGEND_ALIGN,
    Prop {
        object: "legend",
        property: "showTitle",
        kind: PropKind::Bool,
        display: "Title",
    },
    Prop {
        object: "legend",
        property: "titleText",
        kind: PropKind::Text,
        display: "Title text",
    },
    PLOT_COLOR,
    PLOT_TRANSPARENCY,
    OUTLINE[0],
    OUTLINE[1],
    OUTLINE[2],
];

/// The visual's format options: its own, then the Style card's.
pub fn props(d: &Def) -> impl Iterator<Item = &'static Prop> {
    d.props.iter().chain(STYLE_PROPS.iter())
}

/// A format option: `object.property`.
#[derive(Debug, Clone, Copy)]
pub struct Prop {
    pub object: &'static str,
    pub property: &'static str,
    pub kind: PropKind,
    pub display: &'static str,
}

/// One of BIcraft's visuals.
#[derive(Debug)]
pub struct Def {
    /// The kind `visual.set_bicraft_visual` and the renderer name it by.
    pub kind: &'static str,
    /// Its visual type in reports.
    pub guid: &'static str,
    /// `pbiviz.json`'s `visual.name`.
    pub name: &'static str,
    pub display_name: &'static str,
    /// Raised with every change of its TypeScript or of what it bundles.
    pub version: &'static str,
    pub description: &'static str,
    pub roles: &'static [Role],
    /// The roles without a field in which nothing is drawn.
    pub required: &'static [&'static str],
    /// The role that takes the only column of a converted visual (else the first grouping role).
    pub one_column: Option<&'static str>,
    pub props: &'static [Prop],
    /// The `dataViewMappings`.
    pub mappings: fn() -> Value,
    /// The layout module (`src/<kind>.ts`) and the visual's entry (`src/visual.ts`).
    pub layout_ts: &'static str,
    pub visual_ts: &'static str,
    /// The other modules its layout imports (`src/<name>`).
    pub parts_ts: &'static [(&'static str, &'static str)],
    /// The text elements whose text cards it has (`crate::visual_runtime::TEXT_PROPS`'s parts).
    pub text: &'static [&'static str],
}

/// The TypeScript every visual bundles besides its own.
const COMMON_TS: &str = include_str!("bvis/common.ts");
const HOST_TS: &str = include_str!("bvis/host.ts");
const CSS: &str = include_str!("bvis/visual.css");

/// The visual of `kind`.
pub fn def(kind: &str) -> Option<&'static Def> {
    DEFS.iter().copied().find(|d| d.kind == kind)
}

/// The visual whose guid is `guid` (ignoring case).
pub fn def_of_type(guid: &str) -> Option<&'static Def> {
    DEFS.iter().copied().find(|d| d.guid.eq_ignore_ascii_case(guid))
}

fn kinds() -> String {
    DEFS.iter().map(|d| d.kind).collect::<Vec<_>>().join(", ")
}

/// The visual's `capabilities.json`.
pub(crate) fn capabilities(d: &Def) -> Value {
    let mut objects = objects_of(props(d));
    crate::visual_runtime::add_text_objects(&mut objects, d.text);
    crate::identity::add_objects(&mut objects, d.kind);
    let roles: Vec<Value> = d
        .roles
        .iter()
        .map(|r| json!({"displayName": r.display, "name": r.name, "kind": r.kind}))
        .collect();
    let caps = json!({
        "dataRoles": roles,
        "dataViewMappings": (d.mappings)(),
        "objects": objects,
        "privileges": []
    });
    // `supportsHighlight` where highlights can reach the visual: they come on value columns
    // (docs/formats/bicraft-visuals.md "Highlights"), so not for the Venn diagram, which has none
    let highlight = d.roles.iter().any(|r| r.kind == "Measure");
    crate::visual_runtime::with_capabilities(caps, crate::visual_runtime::Uses { highlight })
}

/// The `objects` of `capabilities.json` declaring the properties `list`.
pub(crate) fn objects_of<'a>(list: impl Iterator<Item = &'a Prop>) -> Map<String, Value> {
    let mut objects = Map::new();
    for p in list {
        let o = objects
            .entry(p.object.to_string())
            .or_insert_with(|| json!({"properties": {}}));
        let t = match p.kind {
            PropKind::Num { int: true, .. } => json!({"integer": true}),
            PropKind::Num { .. } => json!({"numeric": true}),
            PropKind::Bool => json!({"bool": true}),
            PropKind::Text => json!({"text": true}),
            PropKind::Color => json!({"fill": {"solid": {"color": true}}}),
            PropKind::Enum(list) => json!({"enumeration": list
                .iter()
                .map(|v| json!({"value": v, "displayName": enum_display(v)}))
                .collect::<Vec<_>>()}),
        };
        if let Some(props) = o.get_mut("properties").and_then(Value::as_object_mut) {
            props.insert(p.property.into(), json!({"displayName": p.display, "type": t}));
        }
    }
    for (name, o) in objects.iter_mut() {
        if let Some(m) = o.as_object_mut() {
            m.insert("displayName".into(), json!(object_display(name)));
        }
    }
    objects
}

fn object_display(name: &str) -> &'static str {
    match name {
        "bins" => "Bins",
        "bands" => "Bands",
        "box" => "Boxes",
        "style" => "Style",
        "colors" => "Colors",
        "labels" => "Data labels",
        "bar" => "Value bar",
        "target" => "Target",
        "axis" => "Value axis",
        "legend" => "Legend",
        "valueAxis" => "Y axis",
        "plotArea" => "Plot area",
        "outline" => "Outline",
        _ => "Options",
    }
}

/// The visual's sources (its project's `src/`).
fn sources(d: &Def) -> BTreeMap<String, String> {
    let mut s = BTreeMap::new();
    s.insert("src/visual.ts".to_string(), d.visual_ts.to_string());
    s.insert(format!("src/{}.ts", d.kind), d.layout_ts.to_string());
    for (name, ts) in d.parts_ts {
        s.insert(format!("src/{name}"), (*ts).to_string());
    }
    s.insert("src/common.ts".to_string(), COMMON_TS.to_string());
    s.insert("src/host.ts".to_string(), HOST_TS.to_string());
    s.insert("src/spec.ts".to_string(), crate::spec_visual::SPEC_TS.to_string());
    crate::visual_runtime::add_scroll(&mut s);
    crate::visual_runtime::add_sources(&mut s, d.kind);
    s
}

/// The visual as a project in memory.
pub(crate) fn project(d: &Def) -> Result<Project, String> {
    BuiltinProject {
        name: d.name,
        guid: d.guid,
        display_name: d.display_name,
        version: d.version,
        description: d.description,
        capabilities: capabilities(d),
        css: format!("{CSS}{}", crate::visual_runtime::CSS),
        sources: sources(d),
    }
    .project()
}

/// A visual's package, built once per process.
fn built(d: &Def) -> Result<&'static Built, String> {
    static BUILT: [OnceLock<Result<Built, String>>; 4] = [const { OnceLock::new() }; 4];
    let i = DEFS
        .iter()
        .position(|x| x.guid == d.guid)
        .ok_or("internal: not one of BIcraft's chart visuals")?;
    BUILT
        .get(i)
        .ok_or("internal: chart visual index out of range")?
        .once(|| Built::of(d.kind, &project(d)?))
        .as_ref()
        .map_err(|e| format!("cannot build the {}: {e}", d.display_name))
}

/// The `.pbiviz` bytes of the visual of `kind`.
pub fn package_bytes(kind: &str) -> Result<Vec<u8>, String> {
    let d = def(kind).ok_or_else(|| format!("unknown BIcraft visual `{kind}` (one of {})", kinds()))?;
    built(d)?.pbiviz().map(<[u8]>::to_vec)
}

/// The data roles of the visual with guid `guid`, for BIcraft's visual registry
/// (`crate::builtin_visuals`).
pub(crate) fn registry_roles(guid: &str) -> Vec<(&'static str, bicraft_visuals::RoleKind, usize)> {
    let Some(d) = def_of_type(guid) else {
        return Vec::new();
    };
    d.roles
        .iter()
        .map(|r| {
            let kind = if r.kind.eq_ignore_ascii_case("Measure") {
                bicraft_visuals::RoleKind::Measure
            } else {
                bicraft_visuals::RoleKind::Grouping
            };
            (r.name, kind, r.max)
        })
        .collect()
}

/// The package of the visual with guid `guid`, for BIcraft's visual registry.
pub(crate) fn registry_package(guid: &str) -> Result<&'static Built, String> {
    built(def_of_type(guid).ok_or("internal: not one of BIcraft's chart visuals")?)
}

/// The layout of `kind` bundled into one script whose value exports `layout` and `dataFromJson`
/// (the golden tests run it under Node).
pub fn layout_script(kind: &str) -> Result<String, String> {
    let d = def(kind).ok_or_else(|| format!("unknown BIcraft visual `{kind}`"))?;
    let mut files = BTreeMap::new();
    files.insert(format!("src/{kind}.ts"), d.layout_ts.to_string());
    for (name, ts) in d.parts_ts {
        files.insert(format!("src/{name}"), (*ts).to_string());
    }
    files.insert("src/common.ts".to_string(), COMMON_TS.to_string());
    files.insert("src/spec.ts".to_string(), crate::spec_visual::SPEC_TS.to_string());
    files.insert(
        "src/golden.ts".to_string(),
        format!(
            "export {{ layout }} from \"./{kind}\";\nexport {{ dataFromJson, layoutSaid, turn }} from \"./common\";\nexport {{ inkOf }} from \"./runtime/contrast\";\n"
        ),
    );
    crate::visual_runtime::add_scroll(&mut files);
    crate::visual_runtime::add_sources(&mut files, "");
    bicraft_tsbuild::bundle(&files, "src/golden.ts").map(|o| o.js)
}

/// A format option's PBIR value as plain JSON (numbers, booleans, `#RRGGBB` for a fill).
fn plain_value(v: &Value) -> Option<Value> {
    let lit = |e: &Value| -> Option<Value> {
        let s = e.get("expr")?.get("Literal")?.get("Value")?.as_str()?;
        Some(match crate::visual_props::parse_lit(s) {
            crate::visual_props::Lit::Bool(b) => json!(b),
            crate::visual_props::Lit::Num(n, _) => json!(n),
            crate::visual_props::Lit::Text(t) => json!(t),
            _ => return None,
        })
    };
    match v.get("solid").and_then(|s| s.get("color")) {
        Some(c) => lit(c),
        None => lit(v),
    }
}

/// The visual's options: `{object: {property: value}}` from its objects' entries without a
/// selector, for the properties the visual declares; a colour set by a measure row by row as
/// `{measure: "[Name]"}`.
pub(crate) fn options_of(d: &Def, v: &Visual) -> Value {
    let mut out = values_of(props(d), v);
    for (object, property) in row_colors(d) {
        if let (Some(f), Some(o)) = (row_color_measure(v, object, property), out.as_object_mut()) {
            let e = o.entry(object.to_string()).or_insert_with(|| json!({}));
            if let Some(e) = e.as_object_mut() {
                e.insert(property.into(), json!({"measure": field_label(&f)}));
            }
        }
    }
    out
}

/// The colour properties a measure may set row by row (a conditional format: the format pane's
/// `fx`), by visual kind: (kind, object, property).
pub const ROW_COLORS: &[(&str, &str, &str)] = &[
    ("bullet", "colors", "value"),
    ("dumbbell", "colors", "start"),
    ("dumbbell", "colors", "end"),
    // the chart pack (G151): where a colour from the data means something, row by row
    ("waterfall", "colors", "increase"),
    ("waterfall", "colors", "decrease"),
    ("scatter", "markers", "color"),
    ("mekko", "colors", "default"),
    ("gauge", "colors", "value"),
    ("gauge", "colors", "good"),
    ("gauge", "colors", "bad"),
    ("ring", "colors", "default"),
    ("card", "cards", "valueColor"),
    // what stands out in a visual identity, by a measure's rule (`identity::RULED`)
    ("bullet", "idAccent", "color"),
    ("dumbbell", "idAccent", "color"),
    ("waterfall", "idAccent", "color"),
    ("mekko", "idAccent", "color"),
    ("scatter", "idAccent", "color"),
    ("ring", "idAccent", "color"),
    ("map", "idAccent", "color"),
    ("org", "idAccent", "color"),
    ("sankey", "idAccent", "color"),
    ("calendar", "idAccent", "color"),
];

/// The colour properties a measure may set for the whole visual, evaluated once without its
/// grouping (the format pane's `fx` on a mark that is no data row: a total, the one gauge), by
/// visual kind: (kind, object, property). The rule sits in the entry without a selector.
const WHOLE_COLORS: &[(&str, &str, &str)] = &[
    ("waterfall", "colors", "total"),
    ("waterfall", "colors", "subtotal"),
    ("gauge", "colors", "value"),
    ("gauge", "colors", "good"),
    ("gauge", "colors", "bad"),
    ("card", "cards", "valueColor"),
];

/// Whether a measure may set colour `object.property` of a visual of kind `kind` as a whole.
pub(crate) fn is_whole_color(kind: &str, object: &str, property: &str) -> bool {
    WHOLE_COLORS.contains(&(kind, object, property))
}

/// The colours of `v`, of kind `kind`, that a measure sets for the whole visual: (object,
/// property, measure).
pub(crate) fn whole_color_measures(kind: &str, v: &Visual) -> Vec<(&'static str, &'static str, FieldRef)> {
    WHOLE_COLORS
        .iter()
        .filter(|(k, ..)| *k == kind)
        .filter_map(|(_, o, p)| Some((*o, *p, color_measure(v, o, p, &|sel| sel.is_none())?)))
        .collect()
}

/// The colour properties a measure may set row by row on a visual of type `visual_type` (one of
/// these visuals or of BIcraft's chart pack): (object, property).
pub fn row_colors_of_type(visual_type: &str) -> Vec<(&'static str, &'static str)> {
    let kind = def_of_type(visual_type)
        .map(|d| d.kind)
        .or_else(|| crate::chart_pack::def_of_type(visual_type).map(|d| d.kind));
    ROW_COLORS
        .iter()
        .filter(|(k, ..)| Some(*k) == kind)
        .map(|(_, o, p)| (*o, *p))
        .collect()
}

/// The selector of a conditional format that applies to every data point: a data view wildcard
/// (the public API's InstancesAndTotals, 0), as the visual's format pane declares it.
fn rule_selector() -> Value {
    json!({"data": [{"dataViewWildcard": {"matchingOption": 0}}]})
}

/// The colour properties of `d` a measure may set row by row: (object, property).
pub fn row_colors(d: &Def) -> impl Iterator<Item = (&'static str, &'static str)> {
    let kind = d.kind;
    ROW_COLORS
        .iter()
        .filter(move |(k, ..)| *k == kind)
        .map(|(_, o, p)| (*o, *p))
}

/// The measure that sets colour `object.property` row by row: in the entry with the wildcard
/// selector (as Desktop writes a rule the format pane declares so) or without a selector.
/// A colour a measure may also set for the whole visual ([`WHOLE_COLORS`]) is set row by row
/// only in the first.
pub(crate) fn row_color_measure(v: &Visual, object: &str, property: &str) -> Option<FieldRef> {
    let kind = v.visual_type.as_deref().and_then(crate::chart_pack::def_of_type);
    let whole = kind.is_some_and(|d| is_whole_color(d.kind, object, property));
    color_measure(v, object, property, &|sel| match sel {
        None => !whole,
        Some(s) => s.get("data").is_some_and(wildcard),
    })
}

/// The measure of colour `object.property` in the first entry whose selector (`None`: it has
/// none) `at` accepts.
fn color_measure(
    v: &Visual,
    object: &str,
    property: &str,
    at: &dyn Fn(Option<&Value>) -> bool,
) -> Option<FieldRef> {
    v.visual_extra
        .get("objects")?
        .get(object)?
        .as_array()?
        .iter()
        .filter(|e| at(e.get("selector").filter(|s| !s.is_null())))
        .find_map(|e| {
            let expr = e
                .get("properties")?
                .get(property)?
                .get("solid")?
                .get("color")?
                .get("expr")?;
            match crate::preview::own::named(Some(expr)) {
                f @ FieldRef::Measure { .. } => Some(f),
                _ => None,
            }
        })
}

/// Whether a selector's `data` is one data view wildcard.
fn wildcard(d: &Value) -> bool {
    d.as_array()
        .is_some_and(|l| l.len() == 1 && l.iter().all(|x| x.get("dataViewWildcard").is_some()))
}

/// [`options_of`] for the properties `list`.
pub(crate) fn values_of<'a>(list: impl Iterator<Item = &'a Prop>, v: &Visual) -> Value {
    let mut out = Map::new();
    let objects = v.visual_extra.get("objects");
    for p in list {
        let Some(val) = objects
            .and_then(|o| o.get(p.object))
            .and_then(Value::as_array)
            .and_then(|l| l.iter().find(|e| e.get("selector").is_none_or(Value::is_null)))
            .and_then(|e| e.get("properties"))
            .and_then(|e| e.get(p.property))
            .and_then(plain_value)
        else {
            continue;
        };
        if let Some(o) = out
            .entry(p.object.to_string())
            .or_insert_with(|| json!({}))
            .as_object_mut()
        {
            o.insert(p.property.into(), val);
        }
    }
    Value::Object(out)
}

/// The cards BIcraft's own Format pane draws for visual `d` (G146), as the chart pack's
/// ([`crate::chart_pack::pane_cards`]): each format object of its capabilities with its
/// properties, their controls and their English and French names. Built once per kind.
pub fn pane_cards(d: &Def) -> Value {
    static CARDS: std::sync::OnceLock<std::collections::BTreeMap<&'static str, Value>> =
        std::sync::OnceLock::new();
    CARDS
        .once(|| {
            DEFS.iter()
                .map(|d| {
                    (
                        d.kind,
                        crate::chart_pack::cards_of_capabilities(d.kind, capabilities(d), |_, _| false),
                    )
                })
                .collect()
        })
        .get(d.kind)
        .cloned()
        .unwrap_or_else(|| json!([]))
}

/// Adds `bicraft_visual: {kind, options, cards, rules?}` to the snapshot object of one of these
/// visuals (`rules`: the colours a measure sets row by row, `{"object.property": "[M]"}`).
pub(crate) fn snapshot_fields(o: &mut Map<String, Value>, v: &Visual) {
    if let Some(d) = v.visual_type.as_deref().and_then(def_of_type) {
        let mut bv = json!({"kind": d.kind, "options": options_of(d, v), "cards": pane_cards(d)});
        let text = crate::visual_runtime::text_of(v);
        if !text.is_empty() {
            bv["text"] = Value::Object(text);
        }
        // the colours a measure sets row by row (the format pane's fx): `{"object.property": "[M]"}`
        let mut rules = Map::new();
        for (object, property) in row_colors(d) {
            if let Some(f) = row_color_measure(v, object, property) {
                rules.insert(format!("{object}.{property}"), json!(field_label(&f)));
            }
        }
        if !rules.is_empty() {
            bv["rules"] = Value::Object(rules);
        }
        o.insert("bicraft_visual".into(), bv);
    }
}

pub(crate) fn field_label(f: &FieldRef) -> String {
    match f {
        FieldRef::Column { table, column } => format!("{table}[{column}]"),
        FieldRef::Measure { measure, .. } => format!("[{measure}]"),
        FieldRef::Aggregation {
            table,
            column,
            function,
        } => format!("{function}({table}[{column}])"),
        FieldRef::Other { .. } => "(field)".into(),
    }
}

/// The PBIR value of colour `object.property` set by measure `m` row by row, marked as a rule
/// (`{"$rule": fill}`) for the writer.
fn rule_value(
    d: &Def,
    object: &str,
    property: &str,
    m: &Value,
    model: Option<&bicraft_model::SemanticModel>,
) -> Result<Value, String> {
    let at = format!("options.{object}.{property}.measure");
    if !row_colors(d).any(|(o, p)| o == object && p == property) {
        let list: Vec<String> = row_colors(d).map(|(o, p)| format!("{o}.{p}")).collect();
        return Err(format!(
            "{at}: the {} takes a measure only on {}",
            d.display_name,
            if list.is_empty() {
                "no colour".to_string()
            } else {
                list.join(", ")
            }
        ));
    }
    let text = m
        .as_str()
        .ok_or_else(|| format!("{at}: a measure such as \"[Colour]\""))?;
    let f = crate::refs::resolve_field(model, text)
        .map_err(|e| format!("{at}: {e}"))?
        .field;
    if !matches!(f, FieldRef::Measure { .. }) {
        return Err(format!("{at}: `{text}` is not a measure"));
    }
    let e = crate::visual_props::field_to_json(&f, None)
        .ok_or_else(|| format!("{at}: `{text}` cannot be written"))?;
    Ok(json!({"$rule": {"solid": {"color": {"expr": e}}}}))
}

/// The checked PBIR value of option `object.property` (null: remove it).
fn option_value(d: &Def, object: &str, property: &str, v: &Value) -> Result<Value, String> {
    let at = format!("options.{object}.{property}");
    let p = props(d)
        .find(|p| p.object == object && p.property == property)
        .ok_or_else(|| {
            let names: Vec<String> = props(d).map(|p| format!("{}.{}", p.object, p.property)).collect();
            format!(
                "{at}: the {} has no such option (one of {})",
                d.display_name,
                names.join(", ")
            )
        })?;
    if v.is_null() {
        return Ok(Value::Null);
    }
    match p.kind {
        PropKind::Num { min, max, int } => {
            let n = v
                .as_f64()
                .filter(|n| n.is_finite())
                .ok_or_else(|| format!("{at}: a number"))?;
            if n < min || n > max || (int && n.fract() != 0.0) {
                let what = if int { "a whole number" } else { "a number" };
                return Err(format!("{at}: {what} from {min} to {max}"));
            }
            Ok(crate::rich::num_lit(n))
        }
        PropKind::Bool => v
            .as_bool()
            .map(crate::rich::bool_lit)
            .ok_or_else(|| format!("{at}: true or false")),
        PropKind::Text => v
            .as_str()
            .filter(|s| s.chars().count() <= 200 && !s.chars().any(char::is_control))
            .map(crate::rich::text_lit)
            .ok_or_else(|| format!("{at}: a text of at most 200 characters")),
        PropKind::Color => {
            let c = v
                .as_str()
                .filter(|c| bicraft_render::bvis::is_color(c))
                .ok_or_else(|| format!("{at}: a colour #RRGGBB"))?;
            Ok(crate::rich::color_lit(&c.to_ascii_uppercase()))
        }
        PropKind::Enum(list) => {
            let s = v
                .as_str()
                .filter(|s| list.contains(s))
                .ok_or_else(|| format!("{at}: one of {}", list.join(", ")))?;
            Ok(crate::rich::text_lit(s))
        }
    }
}

/// The checked options: `(object, property, PBIR value or null to remove)`.
fn checked_options(
    d: &Def,
    p: &Value,
    model: Option<&bicraft_model::SemanticModel>,
) -> Result<Vec<(String, String, Value)>, String> {
    let mut out = Vec::new();
    let Some(o) = p.get("options") else {
        return Ok(out);
    };
    let o = o
        .as_object()
        .ok_or("`options` must be an object {object: {property: value}}")?;
    for (object, props) in o.iter().take(32) {
        let props = props
            .as_object()
            .ok_or_else(|| format!("options.{object}: an object {{property: value}}"))?;
        for (property, v) in props.iter().take(32) {
            out.push((
                object.clone(),
                property.clone(),
                match v.get("measure") {
                    Some(m) => rule_value(d, object, property, m, model)?,
                    None => option_value(d, object, property, v)?,
                },
            ));
        }
    }
    Ok(out)
}

/// The fields of a visual turned into `d`: columns to the grouping roles, measures and
/// aggregations to the measure roles, in the roles' order while they have room.
fn convert_fields(d: &Def, fields: &[FieldBinding]) -> (Vec<FieldBinding>, Vec<Value>) {
    let columns = fields.iter().filter(|b| !is_value_field(&b.field)).count();
    let mut out: Vec<FieldBinding> = Vec::new();
    let mut dropped = Vec::new();
    for b in fields {
        let measure = is_value_field(&b.field);
        let room = |r: &Role, out: &[FieldBinding]| out.iter().filter(|f| f.role == r.name).count() < r.max;
        // the source's Tooltips well goes to the visual's own (bullet, dumbbell)
        let tip = d
            .roles
            .iter()
            .find(|r| r.name == "tooltips" && b.role.eq_ignore_ascii_case("tooltips") && room(r, &out));
        let role = match d.one_column.filter(|_| !measure && columns == 1) {
            _ if tip.is_some() => tip,
            Some(only) => d.roles.iter().find(|r| r.name == only),
            None => d
                .roles
                .iter()
                .filter(|r| (r.kind == "Measure") == measure && r.name != "tooltips")
                .find(|r| room(r, &out)),
        };
        match role {
            Some(r) if !out.iter().any(|f| f.role == r.name && f.field == b.field) => {
                out.push(FieldBinding {
                    role: r.name.into(),
                    field: b.field.clone(),
                    display_name: b.display_name.clone(),
                    show_as: None,
                })
            }
            _ => dropped.push(json!({"role": b.role, "field": field_label(&b.field)})),
        }
    }
    crate::visual_fields::role_by_role(&mut out);
    (out, dropped)
}

/// `visual.set_bicraft_visual {page, visual, kind, options?}`.
pub(crate) fn visual_set_bicraft_visual(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["page", "visual", "kind", "options"])?;
    let key = str_param(p, "page")?;
    let visual = str_param(p, "visual")?;
    let kind = str_param(p, "kind")?;
    let d = def(kind.trim()).ok_or_else(|| {
        format!(
            "kind `{}`: one of {}",
            kind.chars().take(40).collect::<String>(),
            kinds()
        )
    })?;
    let own = crate::report_measures_bind::Own::of_session(s);
    let model = own.as_ref().map(|o| o.model()).or(s.model.as_ref());
    let mut opts = checked_options(d, p, model)?;
    if let Some(own) = &own {
        opts.iter_mut().for_each(|o| own.mark(&mut o.2));
    }
    // everything that can be refused is checked before the report changes
    {
        let (_, r) = parts(s)?;
        let pi = page_index(r, key)?;
        let page = r.pages.get(pi).ok_or("internal: page index out of range")?;
        let vi = visual_index(page, visual)?;
        let v = page
            .visuals
            .get(vi)
            .ok_or("internal: visual index out of range")?;
        if v.visual_type.is_none() {
            return Err(format!("`{}` is a visual group; a group draws no chart", v.name));
        }
    }
    // embedded when missing or older (BIcraft's visual registry, ROADMAP M12.4)
    let b = crate::builtin_visuals::find(d.guid).ok_or("internal: the visual is not registered")?;
    let install = crate::builtin_visuals::ensure(s, b)?;
    let (_, r) = parts(s)?;
    let pi = page_index(r, key)?;
    let page = page_at_mut(r, pi)?;
    let vi = visual_index(page, visual)?;
    let v = page
        .visuals
        .get_mut(vi)
        .ok_or("internal: visual index out of range")?;
    let from = v.visual_type.clone().unwrap_or_default();
    let mut dropped = Vec::new();
    if !from.eq_ignore_ascii_case(d.guid) {
        let (fields, lost) = convert_fields(d, &v.fields);
        v.visual_type = Some(d.guid.into());
        v.fields = fields;
        dropped = lost;
    }
    for (object, property, lit) in &opts {
        let list = crate::rich::object_list(v, "objects", object)?;
        // a value replaces a rule and a rule a value: the rule sits in the wildcard entry
        list.retain_mut(|e| {
            let rule = e
                .get("selector")
                .and_then(|s| s.get("data"))
                .is_some_and(wildcard);
            if rule && let Some(p) = e.get_mut("properties").and_then(Value::as_object_mut) {
                p.remove(property);
                return !p.is_empty();
            }
            true
        });
        let props = crate::rich::plain_props(list)?;
        props.remove(property);
        if let Some(rule) = lit.get("$rule") {
            if props.is_empty() {
                list.retain(|e| {
                    !(e.get("selector").is_none_or(Value::is_null)
                        && e.get("properties")
                            .and_then(Value::as_object)
                            .is_some_and(Map::is_empty))
                });
            }
            let at = list.iter().position(|e| {
                e.get("selector")
                    .and_then(|s| s.get("data"))
                    .is_some_and(wildcard)
            });
            let entry = match at {
                Some(i) => list.get_mut(i),
                None => {
                    list.push(json!({"properties": {}, "selector": rule_selector()}));
                    list.last_mut()
                }
            };
            if let Some(p) = entry
                .and_then(|e| e.get_mut("properties"))
                .and_then(Value::as_object_mut)
            {
                p.insert(property.clone(), rule.clone());
            }
        } else if !lit.is_null() {
            props.insert(property.clone(), lit.clone());
        }
    }
    let mut warnings = Vec::new();
    for r in d.required {
        if !v.fields.iter().any(|f| f.role == *r) {
            warnings.push(format!(
                "no field in the `{r}` role: the visual draws nothing until one is bound (visual.bind {{role: \"{r}\"}})"
            ));
        }
    }
    let fields: Vec<Value> = v
        .fields
        .iter()
        .map(|b| json!({"role": b.role, "field": field_label(&b.field)}))
        .collect();
    let options = options_of(d, v);
    let name = v.name.clone();
    s.report_dirty = true;
    Ok(json!({
        "visual": name,
        "kind": d.kind,
        "visual_type": d.guid,
        "display_name": d.display_name,
        "converted_from": if from.eq_ignore_ascii_case(d.guid) { Value::Null } else { json!(from) },
        "installed": install,
        "fields": fields,
        "dropped": dropped,
        "options": options,
        "warnings": warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every visual builds into a package BIcraft's own reader accepts, under its guid, and its
    /// layout bundles alone.
    #[test]
    fn every_visual_builds_and_reads_back() {
        for d in DEFS {
            let bytes = package_bytes(d.kind).unwrap();
            let read = bicraft_pbix::pbiviz::read_pbiviz(&bytes).unwrap();
            assert_eq!(read.guid, d.guid);
            assert!(layout_script(d.kind).unwrap().contains("layout"), "{}", d.kind);
            assert_eq!(def_of_type(&d.guid.to_lowercase()).map(|x| x.kind), Some(d.kind));
        }
        let mut kinds: Vec<&str> = DEFS.iter().map(|d| d.kind).collect();
        kinds.sort_unstable();
        let mut want = bicraft_render::bvis::KINDS.to_vec();
        want.sort_unstable();
        assert_eq!(kinds, want, "the renderer draws every visual");
    }
}
