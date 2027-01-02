//! BIcraft Calendar Heatmap (docs/formats/chart-pack.md "Calendar heatmap").

use serde_json::{Value, json};

use super::{Def, Object, Prop, PropKind, Role};

pub(crate) const DEF: Def = Def {
    kind: "calendar",
    guid: "bicraftCalendarHeatmap1E3B5D7F9A2C4E6B8D0F",
    name: "bicraftCalendarHeatmap",
    display_name: "BIcraft Calendar Heatmap",
    version: "2.7.0.0",
    description: "A calendar heatmap: one cell per day, weeks as columns and weekdays as rows, coloured by the day's value (BIcraft, docs/formats/chart-pack.md)",
    roles: &[
        Role {
            name: "date",
            kind: "Grouping",
            display: "Date",
            required: true,
        },
        Role {
            name: "value",
            kind: "Measure",
            display: "Value",
            required: true,
        },
    ],
    objects: &[
        super::STYLE,
        Object {
            name: "colors",
            display: "Colors",
            props: &[
                Prop {
                    name: "low",
                    display: "Lowest value",
                    kind: PropKind::Fill,
                    key: "low",
                },
                Prop {
                    name: "high",
                    display: "Highest value",
                    kind: PropKind::Fill,
                    key: "high",
                },
                Prop {
                    name: "empty",
                    display: "Day without data",
                    kind: PropKind::Fill,
                    key: "empty",
                },
                Prop {
                    name: "monthEdge",
                    display: "Line between months",
                    kind: PropKind::Fill,
                    key: "monthEdge",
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
                super::LEGEND[0],
                super::LEGEND[1],
                super::LEGEND[2],
                super::LEGEND[3],
                Prop {
                    name: "limit1",
                    display: "First limit marked",
                    kind: PropKind::Numeric,
                    key: "limit1",
                },
                Prop {
                    name: "limit2",
                    display: "Second limit marked",
                    kind: PropKind::Numeric,
                    key: "limit2",
                },
            ],
        },
        Object {
            name: "range",
            display: "Dates",
            props: &[
                Prop {
                    name: "stripes",
                    display: "One stripe per day",
                    kind: PropKind::Bool,
                    key: "stripes",
                },
                Prop {
                    name: "months",
                    display: "Only the months with data",
                    kind: PropKind::Bool,
                    key: "monthsOnly",
                },
                Prop {
                    name: "sundayFirst",
                    display: "Weeks start on Sunday",
                    kind: PropKind::Bool,
                    key: "sundayFirst",
                },
                Prop {
                    name: "weeks",
                    display: "Only the weeks with data",
                    kind: PropKind::Bool,
                    key: "weeksOnly",
                },
                Prop {
                    name: "fiscalStart",
                    display: "First month of the year (1 to 12)",
                    kind: PropKind::Numeric,
                    key: "fiscalStart",
                },
            ],
        },
    ],
    text: &["labels", "x", "legend"],
    visual_ts: include_str!("calendar_visual.ts"),
    layout_ts: ("calendar.ts", include_str!("calendar.ts")),
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "for": {"in": "date"},
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::calendar::MAX_ROWS}}
        },
        "values": {"select": [{"bind": {"to": "value"}}]}
    })
}
