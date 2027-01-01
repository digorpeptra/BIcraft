//! BIcraft Line / Area+ (docs/formats/chart-pack.md "Line / Area+").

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

/// A threshold's shaded side.
const SIDES: &[(&str, &str)] = &[("above", "Above"), ("below", "Below")];
/// A colour rule's modes.
const RULE_MODES: &[(&str, &str)] = &[
    ("none", "None"),
    ("above", "Above a value"),
    ("below", "Below a value"),
];

/// Each zone: what it is between, its two ends, its name, colour and opacity.
macro_rules! spans {
    ($($n:literal)*) => {
        &[$(
            prop(
                concat!("on", $n),
                concat!("Zone ", $n),
                PropKind::Enum(&[
                    ("none", "None"),
                    ("values", "Between two values"),
                    ("axis", "Between two dates or axis values"),
                ]),
                concat!("zoneOn", $n),
            ),
            prop(concat!("from", $n), concat!("Zone ", $n, ": from"), PropKind::Text, concat!("zoneFrom", $n)),
            prop(concat!("to", $n), concat!("Zone ", $n, ": to"), PropKind::Text, concat!("zoneTo", $n)),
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
    kind: "linearea",
    guid: "bicraftLineAreaPlus9D2B6F4A8C0E3B5D7F1A",
    name: "bicraftLineAreaPlus",
    display_name: "BIcraft Line / Area+",
    version: "2.6.1.0",
    description: "Lines or areas on a continuous date axis, stacked or stacked to 100 %, with a band between two measures, shading beyond up to three thresholds, zones between two values or dates, labels on the last or extreme points, colours by series or by up to three rules, a dashed forecast and series named at the line ends and events over the curve (BIcraft, docs/formats/chart-pack.md)",
    roles: &[
        Role {
            name: "axis",
            kind: "Grouping",
            display: "Axis",
            required: true,
        },
        Role {
            name: "series",
            kind: "Grouping",
            display: "Series",
            required: false,
        },
        Role {
            name: "value",
            kind: "Measure",
            display: "Value",
            required: true,
        },
        Role {
            name: "value2",
            kind: "Measure",
            display: "Second value",
            required: false,
        },
        // a text written on the curve at its row's point
        Role {
            name: "note",
            kind: "Measure",
            display: "Note",
            required: false,
        },
        // what happened, over the curve: a text measure (docs/formats/chart-pack.md "Events")
        Role {
            name: "events",
            kind: "Measure",
            display: "Events",
            required: false,
        },
        super::TOOLTIPS,
    ],
    objects: &[
        super::STYLE,
        Object {
            name: "lines",
            display: "Lines",
            props: &[
                prop("color", "Color", PropKind::Fill, "lineColor"),
                prop("width", "Width", PropKind::Numeric, "lineWidth"),
                prop("markers", "Markers", PropKind::Bool, "markers"),
                prop("emphasize", "Emphasized series", PropKind::Text, "emphasize"),
                prop(
                    "story",
                    "One series in color, the others in gray",
                    PropKind::Bool,
                    "story",
                ),
            ],
        },
        Object {
            name: "notes",
            display: "Notes on the curve",
            props: &[
                prop("at1", "First note: date or axis value", PropKind::Text, "note1At"),
                prop("text1", "First note: text", PropKind::Text, "note1Text"),
                prop(
                    "at2",
                    "Second note: date or axis value",
                    PropKind::Text,
                    "note2At",
                ),
                prop("text2", "Second note: text", PropKind::Text, "note2Text"),
                prop("at3", "Third note: date or axis value", PropKind::Text, "note3At"),
                prop("text3", "Third note: text", PropKind::Text, "note3Text"),
            ],
        },
        Object {
            name: "events",
            display: "Events",
            props: &[prop(
                "titles",
                "Titles beside the marks",
                PropKind::Bool,
                "eventTitles",
            )],
        },
        Object {
            name: "area",
            display: "Area",
            props: &[
                prop("show", "Show", PropKind::Bool, "area"),
                prop("fill", "Color", PropKind::Fill, "areaFill"),
                prop("opacity", "Opacity (%)", PropKind::Numeric, "areaOpacity"),
                prop("stacked", "Stack the series", PropKind::Bool, "stacked"),
                prop("percent", "Stack to 100 %", PropKind::Bool, "percent"),
            ],
        },
        Object {
            name: "seriesColors",
            display: "Series colors",
            props: &[
                prop("series1", "Series 1", PropKind::Fill, "seriesColor1"),
                prop("series2", "Series 2", PropKind::Fill, "seriesColor2"),
                prop("series3", "Series 3", PropKind::Fill, "seriesColor3"),
                prop("series4", "Series 4", PropKind::Fill, "seriesColor4"),
                prop("series5", "Series 5", PropKind::Fill, "seriesColor5"),
                prop("series6", "Series 6", PropKind::Fill, "seriesColor6"),
                prop("series7", "Series 7", PropKind::Fill, "seriesColor7"),
                prop("series8", "Series 8", PropKind::Fill, "seriesColor8"),
                prop("series9", "Series 9", PropKind::Fill, "seriesColor9"),
                prop("series10", "Series 10", PropKind::Fill, "seriesColor10"),
                prop("series11", "Series 11", PropKind::Fill, "seriesColor11"),
                prop("series12", "Series 12", PropKind::Fill, "seriesColor12"),
            ],
        },
        Object {
            name: "band",
            display: "Band between values",
            props: &[
                prop("show", "Show", PropKind::Bool, "band"),
                prop("up", "First value above", PropKind::Fill, "bandUp"),
                prop("down", "First value below", PropKind::Fill, "bandDown"),
                prop("opacity", "Opacity (%)", PropKind::Numeric, "bandOpacity"),
            ],
        },
        Object {
            name: "threshold",
            display: "Threshold",
            props: &[
                prop("show", "Show", PropKind::Bool, "threshold"),
                prop("value", "Value", PropKind::Numeric, "thresholdValue"),
                prop("side", "Shade", PropKind::Enum(SIDES), "thresholdSide"),
                prop("color", "Color", PropKind::Fill, "thresholdColor"),
            ],
        },
        Object {
            name: "threshold2",
            display: "Second threshold",
            props: &[
                prop("show", "Show", PropKind::Bool, "threshold2"),
                prop("value", "Value", PropKind::Numeric, "thresholdValue2"),
                prop("side", "Shade", PropKind::Enum(SIDES), "thresholdSide2"),
                prop("color", "Color", PropKind::Fill, "thresholdColor2"),
            ],
        },
        Object {
            name: "threshold3",
            display: "Third threshold",
            props: &[
                prop("show", "Show", PropKind::Bool, "threshold3"),
                prop("value", "Value", PropKind::Numeric, "thresholdValue3"),
                prop("side", "Shade", PropKind::Enum(SIDES), "thresholdSide3"),
                prop("color", "Color", PropKind::Fill, "thresholdColor3"),
            ],
        },
        Object {
            name: "zones",
            display: "Colored zones",
            props: spans!(1 2 3 4),
        },
        Object {
            name: "rule",
            display: "Color rule",
            props: &[
                prop("mode", "Mode", PropKind::Enum(RULE_MODES), "colorRule"),
                prop("value", "Value", PropKind::Numeric, "ruleValue"),
                prop("color", "Color", PropKind::Fill, "ruleColor"),
            ],
        },
        Object {
            name: "rule2",
            display: "Second color rule",
            props: &[
                prop("mode", "Mode", PropKind::Enum(RULE_MODES), "colorRule2"),
                prop("value", "Value", PropKind::Numeric, "ruleValue2"),
                prop("color", "Color", PropKind::Fill, "ruleColor2"),
            ],
        },
        Object {
            name: "rule3",
            display: "Third color rule",
            props: &[
                prop("mode", "Mode", PropKind::Enum(RULE_MODES), "colorRule3"),
                prop("value", "Value", PropKind::Numeric, "ruleValue3"),
                prop("color", "Color", PropKind::Fill, "ruleColor3"),
            ],
        },
        Object {
            name: "forecast",
            display: "Forecast",
            props: &[
                prop(
                    "from",
                    "From date (yyyy-mm-dd or today)",
                    PropKind::Text,
                    "forecastFrom",
                ),
                prop("color", "Line color", PropKind::Fill, "forecastColor"),
            ],
        },
        Object {
            name: "labels",
            display: "Labels",
            props: &[
                prop(
                    "mode",
                    "Mode",
                    PropKind::Enum(&[
                        ("last", "Last point"),
                        ("minmax", "Lowest and highest"),
                        ("all", "All points"),
                        ("none", "None"),
                    ]),
                    "labelMode",
                ),
                prop("fontSize", "Text size", PropKind::Numeric, "fontSize"),
                prop(
                    "endLabels",
                    "Series names at line ends",
                    PropKind::Bool,
                    "endLabels",
                ),
            ],
        },
        Object {
            name: "axes",
            display: "Axes",
            props: &[
                prop(
                    "type",
                    "Axis type",
                    PropKind::Enum(&[("auto", "Automatic"), ("category", "Categories")]),
                    "axisType",
                ),
                prop("zero", "Start at zero", PropKind::Bool, "yZero"),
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
                super::GRIDLINES[0],
                super::GRIDLINES[1],
                super::GRIDLINES[2],
                super::GRIDLINES[3],
                super::AXIS_COLOR,
            ],
        },
        super::PLOT_AREA,
    ],
    text: &["labels", "x", "xTitle", "y", "yTitle", "legend"],
    visual_ts: include_str!("linearea_visual.ts"),
    layout_ts: ("linearea.ts", include_str!("linearea.ts")),
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "select": [{"bind": {"to": "axis"}}, {"bind": {"to": "series"}}],
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::linearea::MAX_ROWS}}
        },
        "values": {"select": [{"bind": {"to": "value"}}, {"bind": {"to": "value2"}}, {"bind": {"to": "note"}}, {"bind": {"to": "events"}}, {"bind": {"to": "tooltips"}}]}
    })
}
