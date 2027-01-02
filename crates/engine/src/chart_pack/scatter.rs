//! BIcraft Scatter+ (docs/formats/chart-pack.md "Scatter+").

use serde_json::{Value, json};

use super::{Def, Object, Prop, PropKind, Role};

const fn prop(name: &'static str, display: &'static str, kind: PropKind, key: &'static str) -> Prop {
    Prop {
        name,
        display,
        kind,
        key,
    }
}

/// The wells of the measures that give thresholds, on X and on Y.
pub(super) const THRESHOLD_ROLES: [&str; 2] = ["xThresholds", "yThresholds"];
/// The wells of the measures that give the zones' names and colours, in the order of the zones.
pub(super) const ZONE_ROLES: [&str; 2] = ["zoneNames", "zoneColors"];

/// What a threshold stands at (`bands.ts` `KINDS`).
const AT: PropKind = PropKind::Enum(&[
    ("none", "None"),
    ("value", "Given value"),
    ("average", "Average of the points"),
    ("median", "Median of the points"),
    ("percentile", "Percentile of the points"),
]);

/// An axis's thresholds: what each stands at and its value or percentile, then which way is good.
macro_rules! thresholds {
    ($good:literal, $at:literal, $value:literal, $($n:literal)*) => {
        &[
            $(
                prop(concat!("at", $n), concat!("Threshold ", $n), AT, concat!($at, $n)),
                prop(
                    concat!("value", $n),
                    concat!("Threshold ", $n, ": value or percentile"),
                    PropKind::Numeric,
                    concat!($value, $n),
                ),
            )*
            prop("lowGood", "Low values are good", PropKind::Bool, $good),
        ]
    };
}

/// Each zone's own name, colour and opacity.
macro_rules! zones {
    ($($n:literal)*) => {
        &[$(
            prop(concat!("name", $n), concat!("Zone ", $n, ": name"), PropKind::Text, concat!("zoneName", $n)),
            prop(concat!("color", $n), concat!("Zone ", $n, ": color"), PropKind::Fill, concat!("zoneColor", $n)),
            prop(
                concat!("opacity", $n),
                concat!("Zone ", $n, ": opacity (%)"),
                PropKind::Numeric,
                concat!("zoneOpacity", $n),
            ),
        )*]
    };
}

pub(crate) const DEF: Def = Def {
    kind: "scatter",
    guid: "bicraftScatterPlus4E8A2C6F0B3D5A7C9E1F",
    name: "bicraftScatterPlus",
    display_name: "BIcraft Scatter+",
    version: "2.7.0.0",
    description: "A scatter chart that draws its points one by one up to 10,000 and a heat map of more, with marginal distributions, a trend line, quadrants, zones coloured by thresholds and point labels (BIcraft, docs/formats/chart-pack.md)",
    roles: &[
        Role {
            name: "details",
            kind: "Grouping",
            display: "Details",
            required: true,
        },
        Role {
            name: "legend",
            kind: "Grouping",
            display: "Legend",
            required: false,
        },
        Role {
            name: "x",
            kind: "Measure",
            display: "X axis",
            required: true,
        },
        Role {
            name: "y",
            kind: "Measure",
            display: "Y axis",
            required: true,
        },
        Role {
            name: "size",
            kind: "Measure",
            display: "Size",
            required: false,
        },
        Role {
            name: "cellColors",
            kind: "Measure",
            display: "Cell colors",
            required: false,
        },
        Role {
            name: THRESHOLD_ROLES[0],
            kind: "Measure",
            display: "X thresholds",
            required: false,
        },
        Role {
            name: THRESHOLD_ROLES[1],
            kind: "Measure",
            display: "Y thresholds",
            required: false,
        },
        Role {
            name: ZONE_ROLES[0],
            kind: "Measure",
            display: "Zone names",
            required: false,
        },
        Role {
            name: ZONE_ROLES[1],
            kind: "Measure",
            display: "Zone colors",
            required: false,
        },
        super::TOOLTIPS,
    ],
    objects: &[
        super::STYLE,
        Object {
            name: "markers",
            display: "Markers",
            props: &[
                prop("size", "Size", PropKind::Numeric, "markerSize"),
                prop("fill", "Fill", PropKind::Bool, "markerFill"),
                prop("border", "Border", PropKind::Bool, "markerBorder"),
                prop("opacity", "Fill opacity (%)", PropKind::Numeric, "fillOpacity"),
                prop("borderColor", "Border color", PropKind::Fill, "markerBorderColor"),
                prop("color", "Marker color", PropKind::Fill, "markerColor"),
            ],
        },
        Object {
            name: "density",
            display: "Drawing",
            props: &[
                prop(
                    "mode",
                    "Drawing",
                    PropKind::Enum(&[("auto", "Automatic"), ("off", "Points"), ("on", "Heat map")]),
                    "density",
                ),
                prop(
                    "threshold",
                    "Points before the heat map",
                    PropKind::Numeric,
                    "densityThreshold",
                ),
                prop("cellSize", "Cell size", PropKind::Numeric, "hexSize"),
                prop("color", "Color", PropKind::Fill, "densityColor"),
            ],
        },
        Object {
            name: "marginals",
            display: "Marginal distributions",
            props: &[
                prop(
                    "kind",
                    "Kind",
                    PropKind::Enum(&[
                        ("none", "None"),
                        ("histogram", "Histograms"),
                        ("box", "Box strips"),
                    ]),
                    "marginals",
                ),
                prop("color", "Color", PropKind::Fill, "marginalColor"),
            ],
        },
        Object {
            name: "trend",
            display: "Trend line",
            props: &[
                prop("show", "Show", PropKind::Bool, "trendLine"),
                prop("groups", "One line per group", PropKind::Bool, "trendGroups"),
                prop("color", "Color", PropKind::Fill, "trendColor"),
            ],
        },
        Object {
            name: "quadrants",
            display: "Quadrants",
            props: &[
                prop("show", "Show", PropKind::Bool, "quadrants"),
                prop(
                    "at",
                    "Lines at",
                    PropKind::Enum(&[("average", "Averages"), ("value", "Given values")]),
                    "quadrantAt",
                ),
                prop("x", "X value", PropKind::Numeric, "quadrantX"),
                prop("y", "Y value", PropKind::Numeric, "quadrantY"),
                prop("lineColor", "Line color", PropKind::Fill, "quadrantColor"),
                prop("topRight", "Top right label", PropKind::Text, "labelTopRight"),
                prop("topLeft", "Top left label", PropKind::Text, "labelTopLeft"),
                prop(
                    "bottomLeft",
                    "Bottom left label",
                    PropKind::Text,
                    "labelBottomLeft",
                ),
                prop(
                    "bottomRight",
                    "Bottom right label",
                    PropKind::Text,
                    "labelBottomRight",
                ),
            ],
        },
        Object {
            name: "zones",
            display: "Threshold zones",
            props: &[
                prop("show", "Show", PropKind::Bool, "zones"),
                prop(
                    "colors",
                    "Zone colors",
                    PropKind::Enum(&[
                        ("scale", "From bad to good"),
                        ("tone", "From pale to strong"),
                        ("one", "One zone stands out"),
                    ]),
                    "zoneColors",
                ),
                prop("color", "Color", PropKind::Fill, "zoneColor"),
                prop("pick", "Zone that stands out", PropKind::Numeric, "zonePick"),
                prop("opacity", "Opacity (%)", PropKind::Numeric, "zoneOpacity"),
                prop(
                    "names",
                    "Zone names",
                    PropKind::Enum(&[
                        ("inside", "In the zones"),
                        ("legend", "In a legend"),
                        ("none", "None"),
                    ]),
                    "zoneNames",
                ),
                prop(
                    "count",
                    "Points of each zone",
                    PropKind::Enum(&[("share", "Share"), ("count", "Count"), ("none", "None")]),
                    "zoneCount",
                ),
                prop(
                    "points",
                    "Points take the color of their zone",
                    PropKind::Bool,
                    "zonePoints",
                ),
                prop("lineColor", "Line color", PropKind::Fill, "zoneLine"),
            ],
        },
        Object {
            name: "zonesX",
            display: "X thresholds",
            props: thresholds!("xLowGood", "xAt", "xValue", 1 2 3 4),
        },
        Object {
            name: "zonesY",
            display: "Y thresholds",
            props: thresholds!("yLowGood", "yAt", "yValue", 1 2 3 4),
        },
        Object {
            name: "zoneList",
            display: "Each zone",
            props: zones!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25),
        },
        Object {
            name: "labels",
            display: "Labels",
            props: &[
                prop(
                    "mode",
                    "Points labelled",
                    PropKind::Enum(&[
                        ("none", "None"),
                        ("top", "Top points"),
                        ("selected", "Selected points"),
                    ]),
                    "labelMode",
                ),
                prop("count", "How many", PropKind::Numeric, "labelCount"),
                prop("fontSize", "Text size", PropKind::Numeric, "fontSize"),
            ],
        },
        Object {
            name: "legend",
            display: "Legend",
            props: &[
                prop("show", "Show", PropKind::Bool, "showLegend"),
                super::LEGEND[0],
                super::LEGEND[1],
                super::LEGEND[2],
                super::LEGEND[3],
            ],
        },
        Object {
            name: "valueAxis",
            display: "Y axis",
            props: &[
                Prop {
                    name: "start",
                    display: "Start",
                    kind: PropKind::Numeric,
                    key: "yStart",
                },
                Prop {
                    name: "end",
                    display: "End",
                    kind: PropKind::Numeric,
                    key: "yEnd",
                },
                prop("log", "Logarithmic scale", PropKind::Bool, "yLog"),
                prop("reversed", "Reverse the axis", PropKind::Bool, "yReversed"),
                super::GRIDLINES[0],
                super::GRIDLINES[1],
                super::GRIDLINES[2],
                super::GRIDLINES[3],
                super::AXIS_COLOR,
            ],
        },
        Object {
            name: "categoryAxis",
            display: "X axis",
            props: &[
                Prop {
                    name: "start",
                    display: "Start",
                    kind: PropKind::Numeric,
                    key: "xStart",
                },
                Prop {
                    name: "end",
                    display: "End",
                    kind: PropKind::Numeric,
                    key: "xEnd",
                },
                prop("log", "Logarithmic scale", PropKind::Bool, "xLog"),
                prop("reversed", "Reverse the axis", PropKind::Bool, "xReversed"),
            ],
        },
        super::PLOT_AREA,
    ],
    text: &["labels", "x", "xTitle", "y", "yTitle", "legend"],
    visual_ts: include_str!("scatter_visual.ts"),
    layout_ts: ("scatter.ts", include_str!("scatter.ts")),
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "select": [{"bind": {"to": "details"}}, {"bind": {"to": "legend"}}],
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::scatter::MAX_ROWS}}
        },
        "values": {"select": [{"bind": {"to": "x"}}, {"bind": {"to": "y"}}, {"bind": {"to": "size"}}, {"bind": {"to": "cellColors"}}, {"bind": {"to": "xThresholds"}}, {"bind": {"to": "yThresholds"}}, {"bind": {"to": "zoneNames"}}, {"bind": {"to": "zoneColors"}}, {"bind": {"to": "tooltips"}}]}
    })
}
