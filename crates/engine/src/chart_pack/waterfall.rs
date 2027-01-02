//! BIcraft Waterfall+ (docs/formats/waterfall-gauge.md "Waterfall+").

use serde_json::{Value, json};

use super::{Def, Object, Prop, PropKind, Role};

pub(crate) const DEF: Def = Def {
    kind: "waterfall",
    guid: "bicraftWaterfallPlus3C5E7A9B1D2F4A6C8E0B",
    name: "bicraftWaterfallPlus",
    display_name: "BIcraft Waterfall+",
    version: "2.6.1.0",
    description: "A waterfall: a running total step by step with subtotals, a total and a target, upright, lying or as an income statement, coloured by sign, category or rule; several measures become the steps, each broken down by category or not (BIcraft, docs/formats/chart-pack.md)",
    roles: &[
        Role {
            name: "category",
            kind: "Grouping",
            display: "Category",
            required: false,
        },
        Role {
            name: "group",
            kind: "Grouping",
            display: "Group (subtotals)",
            required: false,
        },
        Role {
            name: "subtotal",
            kind: "Grouping",
            display: "Subtotal flag",
            required: false,
        },
        Role {
            name: "target",
            kind: "Measure",
            display: "Target",
            required: false,
        },
        Role {
            name: "values",
            kind: "Measure",
            display: "Values",
            required: true,
        },
        super::TOOLTIPS,
    ],
    objects: &[
        super::STYLE,
        Object {
            name: "waterfall",
            display: "Waterfall",
            props: &[
                Prop {
                    name: "orientation",
                    display: "Orientation",
                    kind: PropKind::Enum(&[
                        ("auto", "Automatic"),
                        ("vertical", "Vertical"),
                        ("horizontal", "Horizontal"),
                        ("statement", "Income statement"),
                    ]),
                    key: "orientation",
                },
                Prop {
                    name: "showTotal",
                    display: "Show the total",
                    kind: PropKind::Bool,
                    key: "showTotal",
                },
                Prop {
                    name: "subtotalEvery",
                    display: "Subtotal every N steps (0: none)",
                    kind: PropKind::Numeric,
                    key: "subtotalEvery",
                },
                Prop {
                    name: "connectors",
                    display: "Connectors",
                    kind: PropKind::Bool,
                    key: "showConnectors",
                },
                Prop {
                    name: "breakdown",
                    display: "Break each measure down by category",
                    kind: PropKind::Bool,
                    key: "breakdown",
                },
                Prop {
                    name: "connectorColor",
                    display: "Connector color",
                    kind: PropKind::Fill,
                    key: "connectorColor",
                },
                Prop {
                    name: "barWidth",
                    display: "Bar width (% of the slot)",
                    kind: PropKind::Numeric,
                    key: "barWidth",
                },
            ],
        },
        Object {
            name: "colors",
            display: "Colors",
            props: &[
                Prop {
                    name: "colorBy",
                    display: "Color by",
                    kind: PropKind::Enum(&[
                        ("sign", "By sign"),
                        ("category", "By category"),
                        ("rule", "By rule"),
                    ]),
                    key: "colorBy",
                },
                Prop {
                    name: "increase",
                    display: "Increase",
                    kind: PropKind::Fill,
                    key: "increaseFill",
                },
                Prop {
                    name: "decrease",
                    display: "Decrease",
                    kind: PropKind::Fill,
                    key: "decreaseFill",
                },
                Prop {
                    name: "total",
                    display: "Total",
                    kind: PropKind::Fill,
                    key: "totalFill",
                },
                Prop {
                    name: "subtotal",
                    display: "Subtotal",
                    kind: PropKind::Fill,
                    key: "subtotalFill",
                },
                Prop {
                    name: "ruleValue",
                    display: "Rule threshold",
                    kind: PropKind::Numeric,
                    key: "ruleValue",
                },
                Prop {
                    name: "ruleAbove",
                    display: "At or above the threshold",
                    kind: PropKind::Fill,
                    key: "ruleAbove",
                },
                Prop {
                    name: "ruleBelow",
                    display: "Below the threshold",
                    kind: PropKind::Fill,
                    key: "ruleBelow",
                },
            ],
        },
        Object {
            name: "labels",
            display: "Labels",
            props: &[
                Prop {
                    name: "mode",
                    display: "Show",
                    kind: PropKind::Enum(&[
                        ("value", "Value"),
                        ("percent", "Percent"),
                        ("both", "Value and percent"),
                        ("none", "None"),
                    ]),
                    key: "labelMode",
                },
                Prop {
                    name: "fontSize",
                    display: "Text size",
                    kind: PropKind::Numeric,
                    key: "fontSize",
                },
                Prop {
                    name: "enableBackground",
                    display: "Background",
                    kind: PropKind::Bool,
                    key: "labelBackground",
                },
                Prop {
                    name: "backgroundColor",
                    display: "Background color",
                    kind: PropKind::Fill,
                    key: "labelBackgroundColor",
                },
                Prop {
                    name: "backgroundTransparency",
                    display: "Background transparency (%)",
                    kind: PropKind::Numeric,
                    key: "labelBackgroundTransparency",
                },
            ],
        },
        Object {
            name: "target",
            display: "Target",
            props: &[
                Prop {
                    name: "fill",
                    display: "Target color",
                    kind: PropKind::Fill,
                    key: "targetFill",
                },
                Prop {
                    name: "width",
                    display: "Target width",
                    kind: PropKind::Numeric,
                    key: "targetWidth",
                },
                super::line_style("style", "Target style", "targetStyle"),
                Prop {
                    name: "varianceColor",
                    display: "Variance text color",
                    kind: PropKind::Fill,
                    key: "varianceColor",
                },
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
        Object {
            name: "legend",
            display: "Legend",
            props: &super::LEGEND,
        },
        super::PLOT_AREA,
        super::OUTLINE,
    ],
    text: &["labels", "x", "xTitle", "y", "yTitle", "legend"],
    visual_ts: include_str!("waterfall_visual.ts"),
    layout_ts: ("waterfall.ts", include_str!("waterfall.ts")),
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "select": [{"bind": {"to": "category"}}, {"bind": {"to": "group"}}, {"bind": {"to": "subtotal"}}],
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::waterfall::MAX_ROWS}}
        },
        "values": {"select": [{"bind": {"to": "values"}}, {"bind": {"to": "target"}}, {"bind": {"to": "tooltips"}}]}
    })
}
