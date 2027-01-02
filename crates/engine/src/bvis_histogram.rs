//! The BIcraft Histogram (docs/formats/bicraft-visuals.md "Histogram"): the values of a numeric
//! column, weighted by a frequency measure, counted in bins of equal width.

use serde_json::{Value, json};

use super::{Def, Prop, PropKind, Role};

pub(super) const DEF: Def = Def {
    kind: "histogram",
    guid: "bicraftHistogram4C8E1A7D3F9B2E6A0D5C",
    name: "bicraftHistogram",
    display_name: "BIcraft Histogram",
    version: "2.7.0.0",
    description: "Counts the values of a numeric column in bins (BIcraft, docs/formats/bicraft-visuals.md)",
    roles: &[
        Role {
            name: "values",
            kind: "Grouping",
            display: "Values",
            max: 1,
        },
        Role {
            name: "frequency",
            kind: "Measure",
            display: "Frequency",
            max: 1,
        },
    ],
    required: &["values"],
    one_column: None,
    props: &[
        Prop {
            object: "bins",
            property: "count",
            kind: PropKind::Num {
                min: 1.0,
                max: 200.0,
                int: true,
            },
            display: "Number of bins",
        },
        Prop {
            object: "bins",
            property: "size",
            kind: PropKind::Num {
                min: 0.0,
                max: 1e15,
                int: false,
            },
            display: "Bin size",
        },
        Prop {
            object: "bins",
            property: "time",
            kind: PropKind::Enum(&bicraft_render::bvis::histogram::TIMES),
            display: "Durations in",
        },
        Prop {
            object: "bins",
            property: "cumulative",
            kind: PropKind::Bool,
            display: "Cumulative",
        },
        Prop {
            object: "bins",
            property: "density",
            kind: PropKind::Bool,
            display: "Density",
        },
        Prop {
            object: "bins",
            property: "curve",
            kind: PropKind::Bool,
            display: "Density curve",
        },
        Prop {
            object: "colors",
            property: "fill",
            kind: PropKind::Color,
            display: "Bars",
        },
        Prop {
            object: "colors",
            property: "curve",
            kind: PropKind::Color,
            display: "Density curve",
        },
        Prop {
            object: "colors",
            property: "grid",
            kind: PropKind::Color,
            display: "Gridlines",
        },
        Prop {
            object: "labels",
            property: "show",
            kind: PropKind::Bool,
            display: "Show",
        },
        Prop {
            object: "axis",
            property: "start",
            kind: PropKind::Num {
                min: -1e15,
                max: 1e15,
                int: false,
            },
            display: "Start",
        },
        Prop {
            object: "axis",
            property: "end",
            kind: PropKind::Num {
                min: -1e15,
                max: 1e15,
                int: false,
            },
            display: "End",
        },
        Prop {
            object: "axis",
            property: "gridlines",
            kind: PropKind::Bool,
            display: "Gridlines",
        },
        Prop {
            object: "axis",
            property: "title",
            kind: PropKind::Bool,
            display: "Title",
        },
        super::GRID_WIDTH,
        super::GRID_STYLE,
        super::AXIS_COLOR,
        super::PLOT_COLOR,
        super::PLOT_TRANSPARENCY,
        super::OUTLINE[0],
        super::OUTLINE[1],
        super::OUTLINE[2],
    ],
    mappings,
    layout_ts: include_str!("bvis/histogram.ts"),
    visual_ts: include_str!("bvis/histogram_visual.ts"),
    parts_ts: &[],
    text: &["labels", "x", "xTitle", "y", "yTitle"],
};

/// Each distinct value of the column is a category (up to 30,000), its frequency the measure.
fn mappings() -> Value {
    json!([{
        "conditions": [{"values": {"max": 1}, "frequency": {"max": 1}}],
        "categorical": {
            "categories": {"for": {"in": "values"}, "dataReductionAlgorithm": {"top": {"count": bicraft_render::cuts::MAX_ROWS}}},
            "values": {"select": [{"bind": {"to": "frequency"}}]}
        }
    }])
}
