//! BIcraft Card (docs/formats/table-pack.md "Card").
//!
//! Role: create visual

use serde_json::{Value, json};

use super::{ALIGN, HEADING, bold, choice, family, fill, italic, numeric, size, switch, underline};
use crate::chart_pack::{Def, OUTLINE, Object, Role, STYLE, TOOLTIPS};

/// The layout's module.
pub(super) const LAYOUT: (&str, &str) = ("card.ts", include_str!("card.ts"));

/// The cards as a ranking, a module the layout takes.
pub(super) const RANKING: (&str, &str) = ("ranking.ts", include_str!("ranking.ts"));

/// Adds the modules of the card alone.
pub(crate) fn add_sources(s: &mut std::collections::BTreeMap<String, String>) {
    s.insert(format!("src/{}", RANKING.0), RANKING.1.to_string());
}

pub(crate) const DEF: Def = Def {
    kind: "card",
    guid: "bicraftCard6B1E9D3A7C5F2084E1D6A9B3C7F",
    name: "bicraftCard",
    display_name: "BIcraft Card",
    version: "2.7.0.0",
    description: "A value with its label, or a card per field, or one per category value with its fields side by side, read from left to right or from right to left (BIcraft, docs/formats/table-pack.md)",
    roles: &[
        Role {
            name: "category",
            kind: "Grouping",
            display: "Category",
            required: false,
        },
        Role {
            name: "values",
            kind: "Measure",
            display: "Values",
            required: true,
        },
        // what a ranking's places are won and lost since
        Role {
            name: "previous",
            kind: "Measure",
            display: "Previous value",
            required: false,
        },
        TOOLTIPS,
    ],
    objects: &[
        STYLE,
        Object {
            name: "layout",
            display: "Layout",
            props: &[
                numeric("columns", "Cards per row (0: automatic)", "cardColumns"),
                choice("align", "Alignment", ALIGN, "cardAlign"),
            ],
        },
        Object {
            name: "cards",
            display: "Cards",
            props: &[
                fill("background", "Background color", "cardFill"),
                fill("valueColor", "Color of the value", "valueColor"),
                switch("accentShow", "Accent bar", "accentShow"),
                fill("accentColor", "Color of the accent bar", "accentColor"),
                numeric("spacing", "Spacing", "cardGap"),
                numeric("padding", "Inner margin", "cardPadding"),
            ],
        },
        Object {
            name: "ranking",
            display: "Ranking",
            props: &[
                switch("show", "Show", "rankShow"),
                choice(
                    "first",
                    "First place",
                    &[("highest", "Highest value"), ("lowest", "Lowest value")],
                    "rankOrder",
                ),
                switch("gap", "Gap to the first", "rankGap"),
                fill("wonColor", "Color of places won", "rankUp"),
                fill("lostColor", "Color of places lost", "rankDown"),
            ],
        },
        OUTLINE,
        HEADING,
        Object {
            name: "cardTitle",
            display: "Card titles",
            props: &[
                family("cardTitleFamily"),
                size("cardTitleSize"),
                bold("cardTitleBold"),
                italic("cardTitleItalic"),
                underline("cardTitleUnderline"),
                fill("color", "Color", "cardTitleColor"),
            ],
        },
        // the values' text card (`crate::visual_runtime::TEXT_PROPS`) under its own name
        Object {
            name: "labels",
            display: "Value",
            props: &[],
        },
        Object {
            name: "categoryLabels",
            display: "Labels",
            props: &[
                switch("show", "Show", "labelShow"),
                choice(
                    "position",
                    "Position",
                    &[("below", "Below"), ("above", "Above")],
                    "labelPosition",
                ),
                family("labelFamily"),
                size("labelSize"),
                bold("labelBold"),
                italic("labelItalic"),
                underline("labelUnderline"),
                fill("color", "Color", "labelColor"),
            ],
        },
    ],
    text: &["labels"],
    visual_ts: include_str!("card_visual.ts"),
    layout_ts: LAYOUT,
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "for": {"in": "category"},
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::card::MAX_ROWS}}
        },
        "values": {"select": [{"for": {"in": "values"}}, {"bind": {"to": "previous"}}, {"for": {"in": "tooltips"}}]}
    })
}
