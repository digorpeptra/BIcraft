//! BIcraft List slicer (docs/formats/table-pack.md "List slicer"). Its type holds the word
//! `slicer`, so the engine's slicer rules (`crate::preview::filters::is_slicer`: the stored
//! `general.filter`, clicks, bookmarks) are its rules too.
//!
//! Role: create slicer

use serde_json::{Value, json};

use super::{HEADING, bold, choice, family, fill, italic, numeric, size, switch, underline};
use crate::chart_pack::{Def, Object, Role, STYLE};

/// The layout's module.
pub(super) const LAYOUT: (&str, &str) = ("slicer.ts", include_str!("slicer.ts"));

pub(crate) const DEF: Def = Def {
    kind: "slicer",
    guid: "bicraftListSlicer3D8C1F6A9E2B7054C6A1F8E3",
    name: "bicraftListSlicer",
    display_name: "BIcraft List slicer",
    version: "1.0.3.0",
    description: "The values of a field to filter the page by, as a list or as buttons, one or several, with a search box, read from left to right or from right to left (BIcraft, docs/formats/table-pack.md)",
    roles: &[Role {
        name: "field",
        kind: "Grouping",
        display: "Field",
        required: true,
    }],
    objects: &[
        STYLE,
        // the names of the built-in slicer's own options, which the engine reads
        Object {
            name: "selection",
            display: "Selection",
            props: &[
                switch("strictSingleSelect", "One item only", "single"),
                switch("singleSelect", "Several items with Ctrl", "withCtrl"),
                switch("selectAllCheckboxEnabled", "Select all", "selectAll"),
            ],
        },
        Object {
            name: "items",
            display: "Items",
            props: &[
                choice(
                    "mode",
                    "Shown as",
                    &[("list", "List"), ("buttons", "Buttons")],
                    "slicerMode",
                ),
                numeric("columns", "Buttons per row (0: automatic)", "slicerColumns"),
                fill("chosen", "Color of the chosen items", "itemFill"),
                fill("chosenText", "Text color of the chosen items", "itemChosenText"),
                fill("background", "Background color", "itemBack"),
                fill("borderColor", "Border color", "itemEdge"),
                numeric("spacing", "Spacing", "itemGap"),
                numeric("rowPadding", "Row padding", "itemPadding"),
                family("itemFamily"),
                size("itemSize"),
                bold("itemBold"),
                italic("itemItalic"),
                underline("itemUnderline"),
                fill("color", "Color", "itemColor"),
            ],
        },
        Object {
            name: "search",
            display: "Search box",
            props: &[switch("show", "Show", "searchBox")],
        },
        HEADING,
    ],
    text: &[],
    visual_ts: include_str!("slicer_visual.ts"),
    layout_ts: LAYOUT,
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "for": {"in": "field"},
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::slicer::MAX_ITEMS}}
        }
    })
}

/// What the visual asks of the host besides: the filter it sets (`general.filter`, the public
/// "Visual Filters API").
pub(super) fn capabilities(caps: &mut Value) {
    caps["objects"]["general"] = json!({"displayName": "General", "properties": {
        "filter": {"displayName": "Filter", "type": {"filter": true}}
    }});
}
