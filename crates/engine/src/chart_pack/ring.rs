//! BIcraft Ring (docs/formats/chart-pack.md "Ring").
//!
//! Role: render visual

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

pub(crate) const DEF: Def = Def {
    kind: "ring",
    guid: "bicraftRing3A7C5E9B1D8F2A6C4E0B7D",
    name: "bicraftRing",
    display_name: "BIcraft Ring",
    version: "2.6.0.0",
    description: "Shares of a total as a ring or a pie: hole, gaps and rounded ends, names beside, inside or in the legend, a figure in the middle, the smallest parts under Other (BIcraft, docs/formats/chart-pack.md)",
    roles: &[
        Role {
            name: "category",
            kind: "Grouping",
            display: "Category",
            required: true,
        },
        Role {
            name: "value",
            kind: "Measure",
            display: "Value",
            required: true,
        },
        Role {
            name: "around",
            kind: "Grouping",
            display: "Around",
            required: false,
        },
        Role {
            name: "multiples",
            kind: "Grouping",
            display: "Small multiples",
            required: false,
        },
        super::TOOLTIPS,
    ],
    objects: &[
        super::STYLE,
        Object {
            name: "ring",
            display: "Ring",
            props: &[
                prop(
                    "innerRadius",
                    "Inner radius (%)",
                    PropKind::Numeric,
                    "innerRadius",
                ),
                prop("corner", "Rounded ends (%)", PropKind::Numeric, "corner"),
                prop("gap", "Gap between the parts", PropKind::Numeric, "gap"),
                prop("startAngle", "Start angle", PropKind::Numeric, "startAngle"),
                prop(
                    "sort",
                    "Order of the parts",
                    PropKind::Enum(&[("largest", "Largest first"), ("data", "As in the data")]),
                    "sort",
                ),
                prop("maxParts", "Most parts", PropKind::Numeric, "maxParts"),
            ],
        },
        Object {
            name: "colors",
            display: "Colors",
            props: &[
                prop("part1", "Part 1", PropKind::Fill, "color1"),
                prop("part2", "Part 2", PropKind::Fill, "color2"),
                prop("part3", "Part 3", PropKind::Fill, "color3"),
                prop("part4", "Part 4", PropKind::Fill, "color4"),
                prop("part5", "Part 5", PropKind::Fill, "color5"),
                prop("part6", "Part 6", PropKind::Fill, "color6"),
                prop("part7", "Part 7", PropKind::Fill, "color7"),
                prop("part8", "Part 8", PropKind::Fill, "color8"),
                prop("default", "Default color", PropKind::Fill, "partFill"),
            ],
        },
        Object {
            name: "labels",
            display: "Labels",
            props: &[
                prop("show", "Show", PropKind::Bool, "showLabels"),
                prop(
                    "place",
                    "Place of the labels",
                    PropKind::Enum(&[
                        ("outside", "Beside the ring"),
                        ("inside", "In the parts"),
                        ("legend", "In the legend"),
                    ]),
                    "labelPlace",
                ),
                prop("names", "Names", PropKind::Bool, "labelNames"),
                prop(
                    "figures",
                    "Figures",
                    PropKind::Enum(&[
                        ("share", "Share"),
                        ("value", "Value"),
                        ("both", "Value and share"),
                        ("none", "None"),
                    ]),
                    "labelFigures",
                ),
                prop("fontSize", "Text size", PropKind::Numeric, "fontSize"),
            ],
        },
        Object {
            name: "middle",
            display: "Figure in the middle",
            props: &[
                prop("show", "Show", PropKind::Bool, "middle"),
                prop(
                    "figure",
                    "Figure",
                    PropKind::Enum(&[("total", "Total"), ("largest", "Share of the largest")]),
                    "middleFigure",
                ),
                prop("text", "Text under the figure", PropKind::Text, "middleText"),
            ],
        },
        Object {
            name: "legend",
            display: "Legend",
            props: &super::LEGEND,
        },
    ],
    text: &["labels", "legend"],
    visual_ts: include_str!("ring_visual.ts"),
    layout_ts: ("ring.ts", include_str!("ring.ts")),
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "select": [{"bind": {"to": "multiples"}}, {"bind": {"to": "category"}}, {"bind": {"to": "around"}}],
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::ring::MAX_ROWS}}
        },
        "values": {"select": [{"bind": {"to": "value"}}, {"bind": {"to": "tooltips"}}]}
    })
}
