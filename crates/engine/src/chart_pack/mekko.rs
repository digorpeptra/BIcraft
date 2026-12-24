//! BIcraft Marimekko (docs/formats/chart-pack.md "Marimekko").

use serde_json::{Value, json};

use super::{Def, Object, Prop, PropKind, Role};

pub(crate) const DEF: Def = Def {
    kind: "mekko",
    guid: "bicraftMarimekko5D7F9B1E3A6C8E0B2D4F6A",
    name: "bicraftMarimekko",
    display_name: "BIcraft Marimekko",
    version: "1.3.18.0",
    description: "A Marimekko chart: 100 % stacked columns whose widths are the categories' shares of the total (BIcraft, docs/formats/chart-pack.md)",
    roles: &[
        Role {
            name: "category",
            kind: "Grouping",
            display: "Category",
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
        super::TOOLTIPS,
    ],
    objects: &[
        super::STYLE,
        Object {
            name: "colors",
            display: "Colors",
            props: &[
                series_color("series1", "Series 1", "color1"),
                series_color("series2", "Series 2", "color2"),
                series_color("series3", "Series 3", "color3"),
                series_color("series4", "Series 4", "color4"),
                series_color("series5", "Series 5", "color5"),
                series_color("series6", "Series 6", "color6"),
                series_color("series7", "Series 7", "color7"),
                series_color("series8", "Series 8", "color8"),
                series_color("series9", "Series 9", "color9"),
                series_color("series10", "Series 10", "color10"),
                series_color("series11", "Series 11", "color11"),
                series_color("series12", "Series 12", "color12"),
                series_color("series13", "Series 13", "color13"),
                series_color("series14", "Series 14", "color14"),
                series_color("series15", "Series 15", "color15"),
                series_color("series16", "Series 16", "color16"),
                series_color("series17", "Series 17", "color17"),
                series_color("series18", "Series 18", "color18"),
                series_color("series19", "Series 19", "color19"),
                series_color("series20", "Series 20", "color20"),
                series_color("default", "Default color", "segmentFill"),
            ],
        },
        Object {
            name: "labels",
            display: "Data labels",
            props: &[
                Prop {
                    name: "show",
                    display: "Show",
                    kind: PropKind::Bool,
                    key: "showLabels",
                },
                Prop {
                    name: "fontSize",
                    display: "Text size",
                    kind: PropKind::Numeric,
                    key: "fontSize",
                },
            ],
        },
        Object {
            name: "legend",
            display: "Legend",
            props: &[
                Prop {
                    name: "show",
                    display: "Show",
                    kind: PropKind::Bool,
                    key: "showLegend",
                },
                Prop {
                    name: "position",
                    display: "Position",
                    kind: PropKind::Enum(&[("Top", "Top"), ("Bottom", "Bottom")]),
                    key: "legendPosition",
                },
            ],
        },
        Object {
            name: "columns",
            display: "Columns",
            props: &[
                Prop {
                    name: "sort",
                    display: "Widest first",
                    kind: PropKind::Bool,
                    key: "sortColumns",
                },
                Prop {
                    name: "widthAxis",
                    display: "Width axis",
                    kind: PropKind::Bool,
                    key: "widthAxis",
                },
            ],
        },
        Object {
            name: "valueAxis",
            display: "Y axis",
            props: &[
                super::GRIDLINES[0],
                super::GRIDLINES[1],
                super::GRIDLINES[2],
                super::GRIDLINES[3],
                super::AXIS_COLOR,
            ],
        },
        super::PLOT_AREA,
        super::OUTLINE,
    ],
    text: &["labels", "x", "xTitle", "y", "yTitle", "legend"],
    visual_ts: include_str!("mekko_visual.ts"),
    layout_ts: ("mekko.ts", include_str!("mekko.ts")),
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "select": [{"bind": {"to": "category"}}, {"bind": {"to": "series"}}],
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::mekko::MAX_ROWS}}
        },
        "values": {"select": [{"bind": {"to": "value"}}, {"bind": {"to": "tooltips"}}]}
    })
}

/// A series colour of the format pane: `colors.<name>`, the layout's `<key>` (none set: the
/// look's palette colour of that series).
const fn series_color(name: &'static str, display: &'static str, key: &'static str) -> Prop {
    Prop {
        name,
        display,
        kind: PropKind::Fill,
        key,
    }
}
