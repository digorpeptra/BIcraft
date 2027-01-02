//! BIcraft's chart pack (ROADMAP M12.3, docs/formats/chart-pack.md): the custom visuals of BIcraft's that
//! [`VISUALS`] lists, charts for the most part, from the organization chart and the Sankey diagram to Scatter+, the map
//! and the ring; the card, the slicer and the matrix are written in [`crate::table_pack`].
//! Each is TypeScript BIcraft writes (`chart_pack/*_visual.ts`, its layout `chart_pack/<kind>.ts`
//! and the shared `kit.ts` and `base.ts`), bundled with BIcraft's visual runtime
//! (`crate::visual_runtime`) by `bicraft_tsbuild` into a `.pbiviz` built once per process.
//! [`install`] embeds a visual's package in the report as `visual.import_custom` does; the
//! snapshot carries `chart_pack: {kind, options}` for a visual of the pack, so `report.render`,
//! PDF export and the app draw it with the renderer's twin layout (`bicraft_render::chart_pack`).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use bicraft_report::Visual;
use bicraft_scan::pool::Once as _;
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Map, Value, json};

use crate::Session;
use crate::builtin_visuals::Built;
use crate::visual_project::{BuiltinProject, Project};

mod calendar;
mod gauge;
pub(crate) mod linearea;
mod map;
mod mekko;
mod org;
mod ring;
mod sankey;
mod scatter;
mod venn;
mod waterfall;

/// A data role of a visual.
#[derive(Debug, Clone, Copy)]
pub struct Role {
    pub name: &'static str,
    /// `Grouping` or `Measure`.
    pub kind: &'static str,
    pub display: &'static str,
    /// The visual draws nothing without a field here.
    pub required: bool,
}

/// The Tooltips well (G151) of the visuals whose built-in counterpart has one (scatter, line,
/// 100 % stacked column, waterfall, gauge): measures shown after the point's own tooltip lines,
/// up to [`bicraft_render::chart_pack::MAX_TOOLTIPS`].
pub(crate) const TOOLTIPS: Role = Role {
    name: "tooltips",
    kind: "Measure",
    display: "Tooltips",
    required: false,
};

/// What a format property holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PropKind {
    Fill,
    Numeric,
    Bool,
    /// A text holding a JSON list of texts (the organization chart's toggled nodes).
    TextList,
    /// A text only a command writes, of any length (a map's outlines of one's own).
    LongText,
    /// A text, at most 200 characters (a label, a series name, a date).
    Text,
    /// The name of one of the fields of a role, as the visual shows it: a drop-down of them, the first when unset.
    OneOf(&'static str),
    /// One of the listed values (`value`, display name): a drop-down in the format pane.
    Enum(&'static [(&'static str, &'static str)]),
    /// A text size in points (6 to 60), as the text cards' `fontSize`.
    FontSize,
    /// A font family (at most 200 characters, no control character), as the text cards'
    /// `fontFamily`.
    FontFamily,
}

/// The Style card every visual of the pack has (BIcraft's look, docs/formats/visual-look.md):
/// its options are the layouts' flat `style…` keys.
pub const STYLE: Object = Object {
    name: "style",
    display: "Style",
    props: &[
        Prop {
            name: "preset",
            display: "Preset",
            kind: PropKind::Enum(crate::bvis::PRESET_ITEMS),
            key: "stylePreset",
        },
        Prop {
            name: "palette",
            display: "Colors",
            kind: PropKind::Enum(crate::bvis::PALETTE_ITEMS),
            key: "stylePalette",
        },
        Prop {
            name: "rounded",
            display: "Rounded corners",
            kind: PropKind::Bool,
            key: "styleRounded",
        },
        Prop {
            name: "gradient",
            display: "Gradient",
            kind: PropKind::Bool,
            key: "styleGradient",
        },
        Prop {
            name: "shadow",
            display: "Shadow",
            kind: PropKind::Bool,
            key: "styleShadow",
        },
        Prop {
            name: "animation",
            display: "Animation",
            kind: PropKind::Bool,
            key: "styleAnimation",
        },
        Prop {
            name: "card",
            display: "Card background",
            kind: PropKind::Bool,
            key: "styleCard",
        },
        Prop {
            name: "pills",
            display: "Value chips",
            kind: PropKind::Bool,
            key: "stylePills",
        },
        Prop {
            name: "direction",
            display: "Reading direction",
            kind: PropKind::Enum(crate::bvis::DIRECTION_ITEMS),
            key: "styleDirection",
        },
        Prop {
            name: "focus",
            display: "Series in color (Bold)",
            kind: PropKind::Text,
            key: "styleFocus",
        },
    ],
};

/// The gridline styles (`bicraft_render::chart_pack` `GRID_STYLES`), under the values Power BI's
/// own charts write for `gridlineStyle`.
const LINE_STYLES: &[(&str, &str)] = &[("solid", "Solid"), ("dashed", "Dashed"), ("dotted", "Dotted")];

/// The gridline rows of a visual's value axis card (`valueAxis`), under the property names of
/// Power BI's own charts.
pub const GRIDLINES: [Prop; 4] = [
    Prop {
        name: "gridlineShow",
        display: "Gridlines",
        kind: PropKind::Bool,
        key: "gridShow",
    },
    Prop {
        name: "gridlineColor",
        display: "Gridline color",
        kind: PropKind::Fill,
        key: "gridColor",
    },
    Prop {
        name: "gridlineThickness",
        display: "Gridline width",
        kind: PropKind::Numeric,
        key: "gridWidth",
    },
    Prop {
        name: "gridlineStyle",
        display: "Gridline style",
        kind: PropKind::Enum(LINE_STYLES),
        key: "gridStyle",
    },
];

/// The colour of an axis or zero line.
pub const AXIS_COLOR: Prop = Prop {
    name: "axisColor",
    display: "Axis line color",
    kind: PropKind::Fill,
    key: "axisColor",
};

/// A line style row (a target marker's).
pub const fn line_style(name: &'static str, display: &'static str, key: &'static str) -> Prop {
    Prop {
        name,
        display,
        kind: PropKind::Enum(LINE_STYLES),
        key,
    }
}

/// The plot area card: a background behind the plot and its transparency, under the property
/// names of Power BI's own charts.
pub const PLOT_AREA: Object = Object {
    name: "plotArea",
    display: "Plot area",
    props: &[
        Prop {
            name: "color",
            display: "Background color",
            kind: PropKind::Fill,
            key: "plotColor",
        },
        Prop {
            name: "transparency",
            display: "Background transparency (%)",
            kind: PropKind::Numeric,
            key: "plotTransparency",
        },
    ],
};

/// The legend's position, alignment and title rows, under the property names of Power BI's own charts.
pub const LEGEND: [Prop; 4] = [
    Prop {
        name: "position",
        display: "Position",
        kind: PropKind::Enum(crate::bvis::PLACE_ITEMS),
        key: "legendPosition",
    },
    Prop {
        name: "align",
        display: "Alignment",
        kind: PropKind::Enum(crate::bvis::ALIGN_ITEMS),
        key: "legendAlign",
    },
    Prop {
        name: "showTitle",
        display: "Title",
        kind: PropKind::Bool,
        key: "legendTitleShow",
    },
    Prop {
        name: "titleText",
        display: "Title text",
        kind: PropKind::Text,
        key: "legendTitle",
    },
];

/// The outline card: an edge around each mark (a bar), its colour and width.
pub const OUTLINE: Object = Object {
    name: "outline",
    display: "Outline",
    props: &[
        Prop {
            name: "show",
            display: "Show",
            kind: PropKind::Bool,
            key: "outlineShow",
        },
        Prop {
            name: "color",
            display: "Color",
            kind: PropKind::Fill,
            key: "outlineColor",
        },
        Prop {
            name: "width",
            display: "Width",
            kind: PropKind::Numeric,
            key: "outlineWidth",
        },
    ],
};

/// A format property and the layout option it feeds.
#[derive(Debug, Clone, Copy)]
pub struct Prop {
    pub name: &'static str,
    pub display: &'static str,
    pub kind: PropKind,
    /// Its key in the layout's `options`.
    pub key: &'static str,
}

/// A format object (a card of the format pane).
#[derive(Debug, Clone, Copy)]
pub struct Object {
    pub name: &'static str,
    pub display: &'static str,
    pub props: &'static [Prop],
}

/// One visual of the pack.
#[derive(Debug, Clone, Copy)]
pub struct Def {
    /// The layout's name (`org`, `venn`, `mekko`, `calendar`).
    pub kind: &'static str,
    /// The visual type in reports (letters and digits, starting with a letter).
    pub guid: &'static str,
    /// `pbiviz.json`'s `visual.name`.
    pub name: &'static str,
    pub display_name: &'static str,
    /// Raised with every change of its TypeScript or of the runtime it bundles.
    pub version: &'static str,
    pub description: &'static str,
    pub roles: &'static [Role],
    pub objects: &'static [Object],
    /// The text elements whose text cards the visual has (`crate::visual_runtime::TEXT_PROPS`'s
    /// parts: `labels`, `x`, `xTitle`, `y`, `yTitle`, `legend`).
    pub text: &'static [&'static str],
    pub(crate) visual_ts: &'static str,
    /// The layout module: its file name under `src/` and its text.
    pub(crate) layout_ts: (&'static str, &'static str),
    /// The categorical mapping (`dataViewMappings[0].categorical`).
    pub(crate) categorical: fn() -> Value,
}

/// The visuals of the pack.
pub const VISUALS: &[Def] = &[
    org::DEF,
    venn::DEF,
    mekko::DEF,
    calendar::DEF,
    sankey::DEF,
    scatter::DEF,
    linearea::DEF,
    waterfall::DEF,
    gauge::DEF,
    crate::table_pack::card::DEF,
    crate::table_pack::slicer::DEF,
    crate::table_pack::matrix::DEF,
    map::DEF,
    ring::DEF,
];

pub(crate) const KIT_TS: &str = include_str!("chart_pack/kit.ts");
pub(crate) const BASE_TS: &str = include_str!("chart_pack/base.ts");
/// The sine and the cosine of the gauge and the ring.
const ARCS_TS: &str = include_str!("chart_pack/arcs.ts");
/// One spelling for a value two columns share (the Sankey, the organization chart).
const SPELLINGS_TS: &str = include_str!("chart_pack/spellings.ts");
/// One series in colour, the others in grey, and notes on the curve (the Line / Area+).
const STORY_TS: &str = include_str!("chart_pack/story.ts");
/// Events over a curve (the Line / Area+).
const EVENTS_TS: &str = include_str!("chart_pack/events.ts");
/// Zones coloured by thresholds (the Scatter+), or between two values or dates (the Line / Area+).
const BANDS_TS: &str = include_str!("chart_pack/bands.ts");
/// The scales of the Scatter+'s axes.
const MULTIPLES_TS: &str = include_str!("chart_pack/multiples.ts");
const SCALES_TS: &str = include_str!("chart_pack/scales.ts");
/// Moves a drawing larger than its visual (the organization chart's tree).
const PAN_TS: &str = include_str!("chart_pack/pan.ts");
pub(crate) const LAYOUTS_TS: &str = include_str!("chart_pack/layouts.ts");
pub(crate) const CSS: &str = include_str!("chart_pack/pack.css");

/// A visual of the pack by its kind, guid, name or display name (any case).
pub fn find(name: &str) -> Option<&'static Def> {
    let n = name.trim();
    VISUALS.iter().find(|d| {
        [d.kind, d.guid, d.name, d.display_name]
            .iter()
            .any(|x| x.eq_ignore_ascii_case(n))
    })
}

/// The most fields role `role` of `d` takes: one, or the renderer's limit for a role of several
/// fields (`bicraft_render::chart_pack::multi_role`: the Waterfall+'s values).
fn role_max(d: &Def, role: &str) -> usize {
    match bicraft_render::chart_pack::multi_role(d.kind) {
        Some((m, max)) if m == role => max,
        _ if role == bicraft_render::chart_pack::map::WITHIN => bicraft_render::chart_pack::map::MAX_WITHIN,
        _ if scatter::THRESHOLD_ROLES.contains(&role) => bicraft_render::chart_pack::bands::MAX_THRESHOLDS,
        _ if scatter::ZONE_ROLES.contains(&role) => bicraft_render::chart_pack::bands::MAX_ZONES,
        _ if role == TOOLTIPS.name => bicraft_render::chart_pack::MAX_TOOLTIPS,
        _ => 1,
    }
}

/// The visual's `capabilities.json`: its roles (one field each but a role of several fields,
/// [`role_max`]) in one categorical
/// mapping, its format objects, and what BIcraft's visual runtime needs.
pub fn capabilities(d: &Def) -> Value {
    let roles: Vec<Value> = d
        .roles
        .iter()
        .map(|r| json!({"displayName": r.display, "name": r.name, "kind": r.kind}))
        .collect();
    let mut cond = Map::new();
    for r in d.roles {
        cond.insert(r.name.into(), json!({"max": role_max(d, r.name)}));
    }
    let mut objects = Map::new();
    for o in d.objects {
        let mut props = Map::new();
        for p in o.props {
            let ty = match p.kind {
                PropKind::Fill => json!({"fill": {"solid": {"color": true}}}),
                PropKind::Numeric => json!({"numeric": true}),
                PropKind::Bool => json!({"bool": true}),
                PropKind::TextList | PropKind::LongText | PropKind::Text => json!({"text": true}),
                PropKind::FontSize => json!({"formatting": {"fontSize": true}}),
                PropKind::FontFamily => json!({"formatting": {"fontFamily": true}}),
                // (the items are the visual's: its TypeScript gives them)
                PropKind::OneOf(_) => json!({"enumeration": []}),
                PropKind::Enum(items) => json!({"enumeration": items
                    .iter()
                    .map(|(value, display)| json!({"value": value, "displayName": display}))
                    .collect::<Vec<_>>()}),
            };
            props.insert(p.name.into(), json!({"displayName": p.display, "type": ty}));
        }
        objects.insert(
            o.name.into(),
            json!({"displayName": o.display, "properties": props}),
        );
    }
    crate::visual_runtime::add_text_objects(&mut objects, d.text);
    crate::identity::add_objects(&mut objects, d.kind);
    let mut caps = json!({
        "dataRoles": roles,
        "dataViewMappings": [{"conditions": [cond], "categorical": (d.categorical)()}],
        "objects": objects,
        "privileges": []
    });
    crate::table_pack::capabilities(d.kind, &mut caps);
    crate::own_language::capabilities(d.kind, &mut caps);
    // `supportsHighlight` where highlights can reach the visual: they come on value columns
    // (docs/formats/bicraft-visuals.md "Highlights"), so not for the Venn diagram, which has none
    let highlight = highlights(d);
    crate::visual_runtime::with_capabilities(caps, crate::visual_runtime::Uses { highlight })
}

/// Whether another visual's selection highlights the visual (it has a measure and draws parts of
/// it); the table pack's visuals are filtered, as a card or a table is.
pub(crate) fn highlights(d: &Def) -> bool {
    !crate::table_pack::has(d.kind) && d.roles.iter().any(|r| r.kind == "Measure")
}

/// The visual's sources: its class (`src/visual.ts`), its layout, the pack's kit and base, the
/// Spec visual's number and date code (`src/spec.ts`) and the runtime.
pub fn sources(d: &Def) -> BTreeMap<String, String> {
    let mut s = BTreeMap::new();
    s.insert("src/visual.ts".to_string(), d.visual_ts.to_string());
    s.insert(format!("src/{}", d.layout_ts.0), d.layout_ts.1.to_string());
    s.insert("src/kit.ts".to_string(), KIT_TS.to_string());
    s.insert("src/base.ts".to_string(), BASE_TS.to_string());
    s.insert("src/spec.ts".to_string(), crate::spec_visual::SPEC_TS.to_string());
    if crate::table_pack::has(d.kind) {
        crate::table_pack::add_sources(&mut s);
    }
    if matches!(d.kind, "org" | "sankey") {
        s.insert("src/spellings.ts".to_string(), SPELLINGS_TS.to_string());
    }
    if d.kind == "linearea" {
        s.insert("src/story.ts".to_string(), STORY_TS.to_string());
        s.insert("src/events.ts".to_string(), EVENTS_TS.to_string());
        s.insert("src/bands.ts".to_string(), BANDS_TS.to_string());
    }
    if d.kind == "scatter" {
        s.insert("src/bands.ts".to_string(), BANDS_TS.to_string());
        s.insert("src/scales.ts".to_string(), SCALES_TS.to_string());
    }
    if d.kind == "card" {
        crate::table_pack::card::add_sources(&mut s);
    }
    if d.kind == "org" {
        s.insert("src/pan.ts".to_string(), PAN_TS.to_string());
        crate::table_pack::add_scroll_sources(&mut s);
    }
    if matches!(d.kind, "gauge" | "ring") {
        s.insert("src/arcs.ts".to_string(), ARCS_TS.to_string());
        s.insert("src/multiples.ts".to_string(), MULTIPLES_TS.to_string());
        crate::visual_runtime::add_scroll(&mut s);
    }
    if d.kind == "map" {
        map::add_sources(&mut s);
    }
    crate::visual_runtime::add_sources(&mut s, d.kind);
    s
}

pub(crate) fn project(d: &Def) -> Result<Project, String> {
    let more = if crate::table_pack::has(d.kind) {
        crate::table_pack::CSS
    } else {
        ""
    };
    BuiltinProject {
        name: d.name,
        guid: d.guid,
        display_name: d.display_name,
        version: d.version,
        description: d.description,
        capabilities: capabilities(d),
        css: format!("{CSS}{more}{}", crate::visual_runtime::CSS),
        sources: sources(d),
    }
    .project()
}

fn built(d: &Def) -> Result<&'static Built, String> {
    static BUILT: [OnceLock<Result<Built, String>>; VISUALS.len()] =
        [const { OnceLock::new() }; VISUALS.len()];
    let i = VISUALS
        .iter()
        .position(|x| x.guid == d.guid)
        .ok_or("internal: not a visual of the chart pack")?;
    BUILT
        .get(i)
        .ok_or("internal: chart pack index out of range")?
        .once(|| Built::of(d.kind, &project(d)?))
        .as_ref()
        .map_err(|e| format!("cannot build {}: {e}", d.display_name))
}

/// A visual's `.pbiviz` bytes.
pub fn package_bytes(d: &Def) -> Result<Vec<u8>, String> {
    built(d)?.pbiviz().map(<[u8]>::to_vec)
}

/// Every layout bundled into one script whose value is the module's exports (`layout(kind,
/// input, w, h)`); the golden tests run it under Node.
pub fn layout_script() -> Result<String, String> {
    let mut files = BTreeMap::new();
    for d in VISUALS {
        files.insert(format!("src/{}", d.layout_ts.0), d.layout_ts.1.to_string());
    }
    files.insert("src/kit.ts".to_string(), KIT_TS.to_string());
    files.insert("src/layouts.ts".to_string(), LAYOUTS_TS.to_string());
    files.insert("src/arcs.ts".to_string(), ARCS_TS.to_string());
    files.insert("src/multiples.ts".to_string(), MULTIPLES_TS.to_string());
    files.insert("src/story.ts".to_string(), STORY_TS.to_string());
    files.insert("src/events.ts".to_string(), EVENTS_TS.to_string());
    files.insert("src/bands.ts".to_string(), BANDS_TS.to_string());
    files.insert("src/scales.ts".to_string(), SCALES_TS.to_string());
    crate::table_pack::card::add_sources(&mut files);
    map::add_sources(&mut files);
    files.insert("src/spec.ts".to_string(), crate::spec_visual::SPEC_TS.to_string());
    crate::table_pack::add_scroll_sources(&mut files);
    crate::visual_runtime::add_scroll(&mut files);
    crate::visual_runtime::add_sources(&mut files, "");
    bicraft_tsbuild::bundle(&files, "src/layouts.ts").map(|o| o.js)
}

/// The data roles of the pack visual with guid `guid`, for BIcraft's visual registry
/// (`crate::builtin_visuals`): each takes as many fields as [`role_max`] says.
pub(crate) fn registry_roles(guid: &str) -> Vec<(&'static str, bicraft_visuals::RoleKind, usize)> {
    let Some(d) = VISUALS.iter().find(|d| d.guid == guid) else {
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
            (r.name, kind, role_max(d, r.name))
        })
        .collect()
}

/// The package of the pack visual with guid `guid`, for BIcraft's visual registry.
pub(crate) fn registry_package(guid: &str) -> Result<&'static Built, String> {
    let d = VISUALS
        .iter()
        .find(|d| d.guid == guid)
        .ok_or("internal: not a visual of the chart pack")?;
    built(d)
}

/// Embeds the visual `name` (kind, guid or name) in the report when it is missing or an older
/// build (a newer one is kept, as for every BIcraft visual: `crate::builtin_visuals::ensure`);
/// returns whether it was embedded now.
pub fn install(s: &mut Session, name: &str) -> Result<bool, String> {
    let d = find(name).ok_or_else(|| {
        format!(
            "`{}` is not a visual of BIcraft's chart pack ({})",
            name.chars().take(60).collect::<String>(),
            VISUALS.iter().map(|d| d.kind).collect::<Vec<_>>().join(", ")
        )
    })?;
    crate::report::parts(s)?;
    let b =
        crate::builtin_visuals::find(d.guid).ok_or("internal: the chart pack visual is not registered")?;
    crate::builtin_visuals::ensure(s, b)
}

/// The visual of the pack whose visual type is `t` (any case).
pub(crate) fn def_of_type(t: &str) -> Option<&'static Def> {
    VISUALS.iter().find(|d| d.guid.eq_ignore_ascii_case(t))
}

/// The value of a format property: the entry without a selector of `objects.<object>`.
pub(crate) fn prop_value<'a>(v: &'a Visual, object: &str, prop: &str) -> Option<&'a Value> {
    crate::bound_values::object_entry(v, object, None)?.get(prop)
}

/// Most node colours read from one Sankey (`nodeColors`).
const MAX_NODE_COLORS: usize = 1000;

/// The Sankey's node colour properties of `colors` by the node's place in its row: the role and
/// which of its fields.
const NODE_FILLS: [(&str, &str, usize); 6] = [
    ("sourceFill", "source", 0),
    ("destinationFill", "destination", 0),
    ("step1Fill", "steps", 0),
    ("step2Fill", "steps", 1),
    ("step3Fill", "steps", 2),
    ("step4Fill", "steps", 3),
];

/// Whether the node colour property `prop` (none of them: true) is the colour of the node `field` gives a row of `v`.
pub(crate) fn colors_node_of(v: &Visual, prop: &str, field: &bicraft_report::FieldRef) -> bool {
    NODE_FILLS
        .iter()
        .find(|(p, _, _)| *p == prop)
        .is_none_or(|(_, role, i)| {
            v.fields
                .iter()
                .filter(|f| f.role == *role)
                .nth(*i)
                .is_some_and(|f| crate::refs::same_field(&f.field, field))
        })
}

/// The column-equals-value comparisons of a selector's `scopeId` (one `Comparison`, or several
/// under `And`), as `(column, literal)`.
fn comparisons<'a>(e: &'a Value, depth: usize, out: &mut Vec<(&'a Value, &'a str)>) {
    if depth > 16 || out.len() > 64 {
        return;
    }
    if let Some(c) = e.get("Comparison") {
        if c.get("ComparisonKind").and_then(Value::as_u64) == Some(0)
            && let (Some(left), Some(lit)) = (
                c.get("Left"),
                c.get("Right")
                    .and_then(|r| r.get("Literal"))
                    .and_then(|l| l.get("Value"))
                    .and_then(Value::as_str),
            )
        {
            out.push((left, lit));
        }
    } else if let Some(a) = e.get("And") {
        for side in ["Left", "Right"] {
            if let Some(x) = a.get(side) {
                comparisons(x, depth + 1, out);
            }
        }
    }
}

/// The Sankey's node colours (`nodeColors`, `[[value, "#RRGGBB"], …]`): each `colors` entry
/// whose selector names a row (the identity of a node's first row, as the TypeScript saves it)
/// colours, under the property of a place in the row ([`NODE_FILLS`]), the value its selector
/// gives the field bound there. Texts, numbers, booleans and dates become the layout's cells; other
/// literals are left out.
fn node_colors(v: &Visual) -> Vec<Value> {
    let entries = v
        .visual_extra
        .get("objects")
        .and_then(|o| o.get("colors"))
        .and_then(Value::as_array);
    let query = bicraft_report::query::effective(v);
    let field = |role: &str, i: usize| {
        query
            .as_ref()
            .and_then(|q| q.get("queryState"))
            .and_then(|s| s.get(role))
            .and_then(|r| r.get("projections"))
            .and_then(Value::as_array)
            .and_then(|l| l.get(i))
            .map(|p| bicraft_report::query::field_ref(p.get("field")))
    };
    let mut out = Vec::new();
    for e in entries.into_iter().flatten() {
        let mut cmp = Vec::new();
        for d in e
            .get("selector")
            .and_then(|s| s.get("data"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(16)
        {
            if let Some(scope) = d.get("scopeId") {
                comparisons(scope, 0, &mut cmp);
            }
        }
        for (prop, role, i) in NODE_FILLS {
            let Some(color) = e
                .get("properties")
                .and_then(|p| p.get(prop))
                .and_then(|x| option(x, PropKind::Fill))
            else {
                continue;
            };
            let Some(f) = field(role, i) else {
                continue;
            };
            let lit = cmp
                .iter()
                .find(|(left, _)| bicraft_report::query::field_ref(Some(left)) == f);
            let cell = match lit.map(|(_, l)| crate::visual_props::parse_lit(l)) {
                Some(crate::visual_props::Lit::Text(t)) => json!(t),
                Some(crate::visual_props::Lit::Num(n, _)) => json!(n),
                Some(crate::visual_props::Lit::Bool(b)) => json!(b),
                // a day, or a moment: the data writes either
                Some(crate::visual_props::Lit::Date(d)) => {
                    if let Some(day) = d.strip_suffix("T00:00:00") {
                        out.push(json!([day, color]));
                    }
                    json!(d)
                }
                _ => continue,
            };
            out.push(json!([cell, color]));
            if out.len() >= MAX_NODE_COLORS {
                return out;
            }
        }
    }
    out
}

fn literal(v: &Value) -> Option<&str> {
    v.get("expr")?.get("Literal")?.get("Value")?.as_str()
}

fn unquote(s: &str) -> Option<String> {
    Some(s.strip_prefix('\'')?.strip_suffix('\'')?.replace("''", "'"))
}

/// A property as the layout's option (`None`: not set or not readable, the layout's default).
fn option(v: &Value, kind: PropKind) -> Option<Value> {
    match kind {
        PropKind::Fill => {
            let lit = literal(v.get("solid")?.get("color")?)?;
            Some(json!(unquote(lit)?))
        }
        PropKind::Numeric => {
            let lit = literal(v)?;
            let n: f64 = lit
                .trim_end_matches(['D', 'L', 'M', 'd', 'l', 'm'])
                .parse()
                .ok()?;
            n.is_finite().then(|| json!(n))
        }
        PropKind::Bool => match literal(v)? {
            "true" => Some(json!(true)),
            "false" => Some(json!(false)),
            _ => None,
        },
        PropKind::TextList => {
            let text = unquote(literal(v)?)?;
            if text.len() > 65_536 {
                return None;
            }
            let list: Vec<Value> = serde_json::from_str::<Value>(&text)
                .ok()?
                .as_array()?
                .iter()
                .filter(|x| x.is_string())
                .take(500)
                .cloned()
                .collect();
            Some(Value::Array(list))
        }
        PropKind::LongText => {
            let text = unquote(literal(v)?)?;
            (!text.is_empty() && text.len() <= bicraft_render::chart_pack::map_own::MAX_TEXT)
                .then(|| json!(text))
        }
        PropKind::Text | PropKind::OneOf(_) => {
            let text = unquote(literal(v)?)?;
            Some(json!(text.chars().take(200).collect::<String>()))
        }
        PropKind::Enum(items) => {
            let text = unquote(literal(v)?)?;
            items.iter().any(|(value, _)| *value == text).then(|| json!(text))
        }
        PropKind::FontSize => {
            let n = option(v, PropKind::Numeric)?.as_f64()?;
            (6.0..=60.0).contains(&n).then(|| json!(n))
        }
        PropKind::FontFamily => {
            let text = unquote(literal(v)?)?;
            (text.chars().count() <= 200 && !text.chars().any(char::is_control)).then(|| json!(text))
        }
    }
}

/// The layout's options of a visual of the pack, from its format properties.
pub fn options(d: &Def, v: &Visual) -> Map<String, Value> {
    let mut out = Map::new();
    for o in d.objects {
        for p in o.props {
            if p.key.is_empty() {
                continue;
            }
            if let Some(x) = prop_value(v, o.name, p.name).and_then(|x| option(x, p.kind)) {
                out.insert(p.key.into(), x);
            }
        }
    }
    out
}

/// The kind of control a capabilities property type takes in BIcraft's Format pane: `color`,
/// `bool`, `number`, `size`, `font`, `units`, `choice` or `text` (none: not offered).
fn control_of(ty: &Value) -> Option<&'static str> {
    let f = ty.get("formatting");
    Some(if ty.get("fill").is_some() {
        "color"
    } else if ty.get("bool").is_some() {
        "bool"
    } else if ty.get("numeric").is_some() || ty.get("integer").is_some() {
        "number"
    } else if ty.get("enumeration").is_some() {
        "choice"
    } else if ty.get("text").is_some() {
        "text"
    } else if f.and_then(|f| f.get("fontSize")).is_some() {
        "size"
    } else if f.and_then(|f| f.get("fontFamily")).is_some() {
        "font"
    } else if f.and_then(|f| f.get("labelDisplayUnits")).is_some() {
        "units"
    } else {
        return None;
    })
}

/// The cards BIcraft's own Format pane draws for visual `d` (G151): each format object of its
/// capabilities, in their order, with its properties, the control each takes and their names in
/// English and French (the same strings its `stringResources` carry): `[{object, en, fr, props:
/// [{name, control, en, fr, items?: [[value, en, fr]]}]}]`. The organization chart's list of
/// toggled nodes, kept by its clicks, is left out. Built once per kind.
pub fn pane_cards(d: &Def) -> Value {
    static CARDS: OnceLock<BTreeMap<&'static str, Value>> = OnceLock::new();
    CARDS
        .once(|| VISUALS.iter().map(|d| (d.kind, build_cards(d))).collect())
        .get(d.kind)
        .cloned()
        .unwrap_or_else(|| json!([]))
}

fn build_cards(d: &Def) -> Value {
    let internal = |object: &str, prop: &str| {
        object == crate::table_pack::matrix::LEVELS
            // (what the tree's Direction row says)
            || (d.kind == "org" && prop == "leftToRight")
            // (the pane has a button for it)
            || (d.kind == "map" && prop == map::FAIR)
            || d.objects.iter().any(|o| {
                o.name == object
                    && o.props
                        .iter()
                        .any(|p| p.name == prop && matches!(p.kind, PropKind::TextList | PropKind::LongText))
            })
    };
    cards_of_capabilities(d.kind, capabilities(d), internal)
}

/// The Format pane's cards of capabilities `caps` of the visual of kind `kind` (this pack's or
/// one of BIcraft's chart visuals, `crate::bvis`), without the properties `internal` names.
pub(crate) fn cards_of_capabilities(
    kind: &str,
    mut caps: Value,
    internal: impl Fn(&str, &str) -> bool,
) -> Value {
    let Ok(strings) = crate::visual_runtime::localize(&mut caps) else {
        return json!([]);
    };
    let fr = strings.get("fr-FR").cloned().unwrap_or(Value::Null);
    let names = |o: &Value| -> (String, String) {
        let en = o
            .get("displayName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let f = o
            .get("displayNameKey")
            .and_then(Value::as_str)
            .and_then(|k| fr.get(k))
            .and_then(Value::as_str)
            .map_or_else(|| en.clone(), str::to_string);
        (en, f)
    };
    let said = |object: &str, prop: &str| crate::identity::said(&caps, object, prop);
    let mut cards = Vec::new();
    for (object, o) in caps
        .get("objects")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        let (en, f) = names(o);
        // (the images of the report are named by the settings of a fill and a ground; `own_language` writes the model's language)
        if en.is_empty() || [crate::patterns::OBJECT, crate::own_language::OBJECT].contains(&object.as_str())
        {
            continue;
        }
        let mut props = Vec::new();
        for (name, p) in o
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            let ty = p.get("type").cloned().unwrap_or(Value::Null);
            let Some(control) = control_of(&ty) else { continue };
            // (the icons of the values have a window of their own)
            if internal(object, name) || (object.as_str(), name.as_str()) == ("idIcons", "list") {
                continue;
            }
            let (pen, pfr) = names(p);
            let mut row = json!({"name": name, "control": control, "en": pen, "fr": pfr});
            if (object.as_str(), name.as_str()) == ("idBars", "round") {
                row["control"] = json!("percent");
            }
            if name == "imageOpacity" {
                row["control"] = json!("percent");
                row["unset"] = json!(100);
            }
            // another setting says the same: shown where the report sets this one
            if said(object, name) {
                row["said"] = json!(true);
            }
            // a colour a measure may set, row by row (true) or for the whole visual (`whole`):
            // its "Bind to a measure" picker
            if crate::bvis::ROW_COLORS
                .iter()
                .any(|(k, o, q)| *k == kind && o == object && q == name)
            {
                row["fx"] = json!(true);
            } else if crate::bvis::is_whole_color(kind, object, name) {
                row["fx"] = json!("whole");
            }
            if let Some(items) = ty.get("enumeration").and_then(Value::as_array) {
                row["items"] = Value::Array(
                    items
                        .iter()
                        .map(|i| {
                            let (ien, ifr) = names(i);
                            json!([i.get("value").cloned().unwrap_or(Value::Null), ien, ifr])
                        })
                        .collect(),
                );
            }
            props.push(row);
        }
        if !props.is_empty() {
            cards.push(json!({"object": object, "en": en, "fr": f, "props": props}));
        }
    }
    Value::Array(cards)
}

/// Whether a grouping role of `d` has a field in `v`.
fn grouped(d: &Def, v: &Visual) -> bool {
    let groups = |role: &str| {
        d.roles
            .iter()
            .any(|r| r.kind == "Grouping" && r.name.eq_ignore_ascii_case(role))
    };
    v.fields.iter().any(|b| groups(&b.role))
}

/// Marks the colours of `cards` a measure may set for the whole visual as set so.
fn whole_rules(cards: &mut Value, kind: &str) {
    for card in cards.as_array_mut().into_iter().flatten() {
        let object = card
            .get("object")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let props = card.get_mut("props").and_then(Value::as_array_mut);
        for p in props.into_iter().flatten() {
            let name = p.get("name").and_then(Value::as_str).unwrap_or("");
            if crate::bvis::is_whole_color(kind, &object, name) {
                p["fx"] = json!("whole");
            }
        }
    }
}

/// The layout option colour `object.property` of `d` feeds.
pub(crate) fn option_key(d: &Def, object: &str, property: &str) -> Option<&'static str> {
    let o = d.objects.iter().find(|o| o.name == object)?;
    let p = o.props.iter().find(|p| p.name == property)?;
    Some(p.key)
}

/// Adds `chart_pack: {kind, visual, options, cards}` to the snapshot object of a visual of the
/// pack.
pub(crate) fn snapshot_fields(o: &mut Map<String, Value>, v: &Visual, today: f64) {
    let Some(d) = v.visual_type.as_deref().and_then(def_of_type) else {
        return;
    };
    let mut opts = options(d, v);
    if d.kind == "sankey" {
        // each node's own colour, saved with the identity of its first row as its selector
        let named = node_colors(v);
        if !named.is_empty() {
            opts.insert("nodeColors".into(), Value::Array(named));
        }
    }
    let mut cp = json!({"kind": d.kind, "visual": d.display_name, "options": opts, "cards": pane_cards(d)});
    named_items(d, o, &mut cp);
    let text = crate::visual_runtime::text_of(v);
    if !text.is_empty() {
        cp["text"] = Value::Object(text);
    }
    // the colours a measure sets row by row (the format pane's fx): `{"object.property": "[M]"}`
    let mut rules = Map::new();
    for (object, property) in crate::bvis::row_colors_of_type(d.guid) {
        if let Some(f) = crate::bvis::row_color_measure(v, object, property) {
            rules.insert(
                format!("{object}.{property}"),
                json!(crate::bvis::field_label(&f)),
            );
        }
    }
    for (object, property, f) in crate::bvis::whole_color_measures(d.kind, v) {
        rules.insert(
            format!("{object}.{property}"),
            json!(crate::bvis::field_label(&f)),
        );
    }
    // without a grouping, a gauge's or a card's colours are the one gauge's: Power BI evaluates no row's rule
    if matches!(d.kind, "gauge" | "card") && !grouped(d, v) {
        whole_rules(&mut cp["cards"], d.kind);
    }
    if !rules.is_empty() {
        cp["rules"] = Value::Object(rules);
    }
    if d.kind == "linearea" {
        // today (its midnight read as UTC, ms since 1970) for a forecast from `today`
        cp["today"] = json!((today - 25_569.0) * 86_400_000.0);
    }
    o.insert("chart_pack".into(), cp);
}

/// Gives the drop-downs of field names ([`PropKind::OneOf`]) in `cp`'s cards their items: the names the
/// visual's `fields` show under, and the one written when no field has it.
fn named_items(d: &Def, visual: &Map<String, Value>, cp: &mut Value) {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    for (o, p, role) in d.objects.iter().flat_map(|o| {
        o.props.iter().filter_map(move |p| match p.kind {
            PropKind::OneOf(role) => Some((o, p, role)),
            _ => None,
        })
    }) {
        let written = cp.pointer(&format!("/options/{}", p.key)).and_then(Value::as_str);
        let mut names: Vec<String> = visual
            .get("fields")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|f| text(f, "role").eq_ignore_ascii_case(role))
            .map(|f| {
                Some(text(f, "label"))
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| text(f, "name"))
            })
            .collect();
        if let Some(w) = written.filter(|w| !w.is_empty() && !names.iter().any(|n| n == w)) {
            names.push(w.to_string());
        }
        let row = cp
            .get_mut("cards")
            .and_then(Value::as_array_mut)
            .and_then(|cards| cards.iter_mut().find(|c| text(c, "object") == o.name))
            .and_then(|c| c.get_mut("props"))
            .and_then(Value::as_array_mut)
            .and_then(|props| props.iter_mut().find(|r| text(r, "name") == p.name));
        if let Some(row) = row {
            row["items"] = names.iter().map(|n| json!([n, n, n])).collect();
        }
    }
}

/// Longest node id a toggle takes (500 of them stay within the 64 KiB `tree.toggled` read).
const MAX_NODE_ID: usize = 100;

/// The organization chart's toggled node ids of `v` after a click on node `id`'s collapse
/// button, as its TypeScript computes them (`org_visual.ts` `flip`): `current` (the reader's
/// list) or the stored `tree.toggled`, without `id` when it was there, else with `id` added
/// last (the newest [`bicraft_render::chart_pack::org::MAX_TOGGLED`] kept).
pub(crate) fn toggled_after(
    v: &Visual,
    current: Option<&[String]>,
    id: &str,
    keys: &TextStorage,
) -> Result<Vec<String>, String> {
    if !v
        .visual_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case(org::DEF.guid))
    {
        return Err(format!("visual `{}` is not a BIcraft Org Chart", v.name));
    }
    if id.is_empty() || id.chars().count() > MAX_NODE_ID {
        return Err(format!("`id` must be a node id of 1 to {MAX_NODE_ID} characters"));
    }
    let mut list: Vec<String> = match current {
        Some(c) => c.to_vec(),
        None => stored_toggled(v),
    };
    // `id` or another spelling of it the model stores as one value (`keys`)
    let before = list.len();
    list.retain(|x| x != id && !keys.equivalent(x, id));
    if list.len() == before {
        list.push(id.to_string());
        let max = bicraft_render::chart_pack::org::MAX_TOGGLED;
        if list.len() > max {
            list.drain(..list.len() - max);
        }
    }
    Ok(list)
}

/// The organization chart's stored `tree.toggled` ids.
pub(crate) fn stored_toggled(v: &Visual) -> Vec<String> {
    prop_value(v, "tree", "toggled")
        .and_then(|x| option(x, PropKind::TextList))
        .and_then(|x| x.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect()
}

/// The `tree.toggled` text literal of `list` (a JSON list, as the TypeScript persists it).
fn toggled_text(list: &[String]) -> String {
    Value::Array(list.iter().map(|x| json!(x)).collect()).to_string()
}

/// Writes `list` as `v`'s `tree.toggled` (the entry without a selector), for the reader's view
/// state; the editing view saves it with `visual.toggle_node`.
pub(crate) fn put_toggled(v: &mut Visual, list: &[String]) {
    let lit = json!({"expr": {"Literal": {"Value": crate::visual_props::quote(&toggled_text(list))}}});
    let objects = v.visual_extra.entry("objects").or_insert_with(|| json!({}));
    let Some(objects) = objects.as_object_mut() else {
        return;
    };
    let tree = objects.entry("tree").or_insert_with(|| json!([]));
    let Some(entries) = tree.as_array_mut() else {
        return;
    };
    let at = entries
        .iter()
        .position(|e| e.get("selector").is_none_or(Value::is_null));
    let entry = match at {
        Some(i) => entries.get_mut(i),
        None => {
            entries.push(json!({"properties": {}}));
            entries.last_mut()
        }
    };
    if let Some(props) = entry
        .and_then(|e| e.as_object_mut())
        .map(|e| e.entry("properties").or_insert_with(|| json!({})))
        .and_then(Value::as_object_mut)
    {
        props.insert("toggled".into(), lit);
    }
}

/// `visual.toggle_node {page, visual, id}`: a click on an organization chart node's collapse
/// button in the editing view, saved as the TypeScript persists it in Power BI Desktop
/// (`tree.toggled`, through `visual.format`), undoable.
pub(crate) fn visual_toggle_node(s: &mut Session, p: &Value) -> Result<Value, String> {
    crate::params::allow(p, &["page", "visual", "id"])?;
    let id = p
        .get("id")
        .and_then(Value::as_str)
        .ok_or("`id` (the node's id, a text) is required")?;
    let report = crate::report::report_ref(s)?;
    let (page, v) = crate::interact::find_visual(report, p)?;
    let list = toggled_after(v, None, id, &crate::datasrc::member_keys(s.model.as_ref()))?;
    let (page, visual) = (page.name.clone(), v.name.clone());
    crate::visual_props::visual_format(
        s,
        &json!({"page": page, "visual": visual, "objects": [
            {"object": "tree", "property": "toggled", "value": toggled_text(&list)}
        ]}),
    )?;
    Ok(json!({"page": page, "visual": visual, "id": id, "toggled": list}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each visual's TypeScript builds into its package, which BIcraft's own reader accepts, and
    /// the layouts bundle on their own.
    #[test]
    fn the_pack_builds_and_reads_back() {
        for d in VISUALS {
            let bytes = package_bytes(d).unwrap();
            let read = bicraft_pbix::pbiviz::read_pbiviz(&bytes).unwrap();
            assert_eq!(read.guid, d.guid);
            // the layout's cells are the roles but the Tooltips well, which comes last and which
            // the renderer reads from the data (G151), and the card's previous value, which it reads
            // beside the cells for the ranking (G1217)
            let beside = |r: &Role| {
                r.name == TOOLTIPS.name
                    || scatter::THRESHOLD_ROLES.contains(&r.name)
                    || scatter::ZONE_ROLES.contains(&r.name)
                    || (d.kind == "card" && r.name == "previous")
                    // (what says where a location is, which the map reads beside the cells)
                    || r.name == bicraft_render::chart_pack::map::WITHIN
            };
            let cells: Vec<&Role> = d.roles.iter().filter(|r| !beside(r)).collect();
            if cells.len() < d.roles.len() {
                assert_eq!(d.roles.last().map(|r| r.name), Some(TOOLTIPS.name), "{}", d.kind);
            }
            assert_eq!(
                bicraft_render::chart_pack::roles(d.kind).len(),
                cells.len(),
                "{}",
                d.kind
            );
            for (r, want) in cells.iter().zip(bicraft_render::chart_pack::roles(d.kind)) {
                assert_eq!(r.name, *want, "{}", d.kind);
            }
        }
        assert!(layout_script().unwrap().contains("layoutVenn"));
        assert_eq!(find("VENN").map(|d| d.kind), Some("venn"));
        assert!(find("nope").is_none());
    }

    fn column(prop: &str) -> Value {
        json!({"Column": {"Expression": {"SourceRef": {"Entity": "M"}}, "Property": prop}})
    }

    fn equals(prop: &str, lit: &str) -> Value {
        json!({"Comparison": {"ComparisonKind": 0, "Left": column(prop), "Right": {"Literal": {"Value": lit}}}})
    }

    fn fill(c: &str) -> Value {
        json!({"solid": {"color": {"expr": {"Literal": {"Value": format!("'{c}'")}}}}})
    }

    /// A Sankey's node colours come from `colors` entries whose selector names a row (`And` of the
    /// row's values) or a value, under the property of the node's place: the value the selector
    /// gives the field bound at that place (G113).
    #[test]
    fn sankey_node_colours_read_the_value_of_their_place() {
        let q = json!({"queryState": {
            "source": {"projections": [{"field": column("Grp"), "queryRef": "M.Grp"}]},
            "destination": {"projections": [{"field": column("Item"), "queryRef": "M.Item"}]},
            "steps": {"projections": [{"field": column("Via"), "queryRef": "M.Via"}, {"field": column("Day"), "queryRef": "M.Day"}]}
        }});
        let row = |a: Value, b: Value| json!({"data": [{"scopeId": {"And": {"Left": a, "Right": b}}}]});
        let objects = json!({"colors": [
            {"properties": {"node1": fill("#111111")}},
            {"properties": {"destinationFill": fill("#00AA00")}, "selector": row(equals("Grp", "'P'"), equals("Item", "'i2'"))},
            {"properties": {"sourceFill": fill("#0000FF")}, "selector": {"data": [{"scopeId": equals("Grp", "'Q'")}]}},
            // no comparison on the source field: nothing to colour
            {"properties": {"sourceFill": fill("#FF0000")}, "selector": {"data": [{"scopeId": equals("Item", "'i3'")}]}},
            {"properties": {"step1Fill": fill("#123456")}, "selector": row(equals("Via", "7L"), equals("Grp", "'P'"))},
            // a day is named as the data writes it, alone or with its hour
            {"properties": {"step2Fill": fill("#654321")}, "selector": row(equals("Day", "datetime'2024-01-02T00:00:00'"), equals("Grp", "'P'"))}
        ]});
        let mut v = Visual {
            visual_type: Some(sankey::DEF.guid.into()),
            fields: bicraft_report::query::derive(Some(&q)),
            ..Visual::default()
        };
        v.visual_extra.insert("query".into(), q);
        v.visual_extra.insert("objects".into(), objects);
        assert_eq!(
            node_colors(&v),
            vec![
                json!(["i2", "#00AA00"]),
                json!(["Q", "#0000FF"]),
                json!([7.0, "#123456"]),
                json!(["2024-01-02", "#654321"]),
                json!(["2024-01-02T00:00:00", "#654321"])
            ]
        );
        // the entry without a selector stays the colour by place
        assert_eq!(
            options(&sankey::DEF, &v).get("nodeColor1"),
            Some(&json!("#111111"))
        );
    }
}
