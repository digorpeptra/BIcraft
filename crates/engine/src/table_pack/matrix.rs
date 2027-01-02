//! BIcraft Matrix (docs/formats/table-pack.md "Matrix"). Its roles are named as the built-in
//! matrix's, so the engine's matrix rules (`crate::preview::is_matrix`: subtotals evaluated level
//! by level, the saved expansion, the reader's own) are its rules too.
//!
//! Role: create matrix

use serde_json::{Value, json};

use super::{ALIGN_AUTO, HEADING, bold, choice, family, fill, italic, numeric, size, switch, underline};
use crate::chart_pack::{Def, GRIDLINES, Object, Prop, PropKind, Role, STYLE};

/// The layout's module.
pub(super) const LAYOUT: (&str, &str) = ("matrix.ts", include_str!("matrix.ts"));

/// What the rule of the cells colours.
const PAINT: &[(&str, &str)] = &[("ground", "Background"), ("text", "Text"), ("icon", "An icon")];

/// The format object of the total and subtotal API's own switches: its defaults stand.
pub(crate) const LEVELS: &str = "subtotalLevels";

pub(crate) const GUID: &str = "bicraftMatrix7F2A5C9D1E8B4036A7D2C5E9";

pub(crate) const DEF: Def = Def {
    kind: "matrix",
    guid: GUID,
    name: "bicraftMatrix",
    display_name: "BIcraft Matrix",
    version: "2.7.0.0",
    description: "Row and column members with their values where they meet, expanded and collapsed, with subtotals and headers that stay in place, read from left to right or from right to left (BIcraft, docs/formats/table-pack.md)",
    roles: &[
        Role {
            name: "Rows",
            kind: "Grouping",
            display: "Rows",
            required: false,
        },
        Role {
            name: "Columns",
            kind: "Grouping",
            display: "Columns|matrix",
            required: false,
        },
        Role {
            name: "Values",
            kind: "Measure",
            display: "Values",
            required: true,
        },
    ],
    objects: &[
        STYLE,
        HEADING,
        Object {
            name: "columnHeaders",
            display: "Column headers",
            props: &[
                family("colHeadFamily"),
                size("colHeadSize"),
                bold("colHeadBold"),
                italic("colHeadItalic"),
                underline("colHeadUnderline"),
                fill("color", "Color", "colHeadColor"),
                fill("background", "Background color", "colHeadFill"),
                choice("align", "Alignment", ALIGN_AUTO, "colHeadAlign"),
            ],
        },
        Object {
            name: "rowHeaders",
            display: "Row headers",
            props: &[
                family("rowHeadFamily"),
                size("rowHeadSize"),
                bold("rowHeadBold"),
                italic("rowHeadItalic"),
                underline("rowHeadUnderline"),
                fill("color", "Color", "rowHeadColor"),
                fill("background", "Background color", "rowHeadFill"),
                numeric("indent", "Indent of each level", "rowIndent"),
            ],
        },
        // the values' text card (`crate::visual_runtime::TEXT_PROPS`) under its own name
        Object {
            name: "labels",
            display: "Values",
            props: &[
                fill("background", "Background color", "valueFill"),
                choice("align", "Alignment", ALIGN_AUTO, "valueAlign"),
                switch("onRows", "Values on rows", "valuesOnRows"),
            ],
        },
        Object {
            name: "subTotals",
            display: "Subtotals and totals",
            props: &[
                switch("rowSubtotals", "Row totals", "rowSubtotals"),
                switch("columnSubtotals", "Column totals", "columnSubtotals"),
                Prop {
                    name: "label",
                    display: "Name of the totals",
                    kind: PropKind::Text,
                    key: "totalLabel",
                },
                fill("background", "Background color", "totalFill"),
                fill("color", "Text color", "totalColor"),
            ],
        },
        Object {
            name: "widths",
            display: "Column widths",
            props: &[
                switch("fill", "Fill the width", "fillWidth"),
                numeric("rowHead", "Row headers (0: automatic)", "rowHeadWidth"),
                numeric("column", "Value columns (0: automatic)", "columnWidth"),
                Prop {
                    name: "byValue",
                    display: "Width of the columns of a value",
                    kind: PropKind::Text,
                    key: "columnWidths",
                },
            ],
        },
        Object {
            name: "bars",
            display: "Bars in the cells",
            props: &[
                switch("show", "Show", "barsShow"),
                Prop {
                    name: "value",
                    display: "Value",
                    kind: PropKind::OneOf("Values"),
                    key: "barsValue",
                },
                fill("color", "Color", "barsColor"),
                fill("negative", "Color under zero", "barsNegative"),
            ],
        },
        Object {
            name: "rules",
            display: "Colors and icons by rule",
            props: &[
                switch("show", "Show", "rulesShow"),
                Prop {
                    name: "value",
                    display: "Value",
                    kind: PropKind::OneOf("Values"),
                    key: "rulesValue",
                },
                choice("paint", "What is colored", PAINT, "rulesPaint"),
                numeric("limit1", "First limit", "rulesLimit1"),
                numeric("limit2", "Second limit", "rulesLimit2"),
                fill("low", "Lowest color", "rulesLow"),
                fill("middle", "Middle color", "rulesMiddle"),
                fill("high", "Highest color", "rulesHigh"),
            ],
        },
        Object {
            name: "rowLine",
            display: "Line for each row",
            props: &[
                switch("show", "In place of the dates in Columns", "lineShow"),
                fill("color", "Color", "lineColor"),
            ],
        },
        Object {
            name: "grid",
            display: "Grid",
            props: &[
                GRIDLINES[0],
                GRIDLINES[1],
                GRIDLINES[2],
                GRIDLINES[3],
                fill("axisColor", "Line under the headers", "axisColor"),
                switch("bands", "Shade every other row", "bands"),
                fill("bandColor", "Color of the shaded rows", "bandColor"),
                switch("verticalShow", "Vertical gridlines", "verticalShow"),
                numeric("rowPadding", "Row padding", "rowPadding"),
            ],
        },
    ],
    text: &["labels"],
    visual_ts: include_str!("matrix_visual.ts"),
    layout_ts: LAYOUT,
    categorical: matrix,
};

/// The matrix mapping (in the place of the pack's categorical one, [`capabilities`]).
fn matrix() -> Value {
    json!({
        "rows": {
            "for": {"in": "Rows"},
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::matrix::MAX_ROWS}}
        },
        "columns": {
            "for": {"in": "Columns"},
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::matrix::MAX_COLS}}
        },
        "values": {"select": [{"for": {"in": "Values"}}]}
    })
}

/// What the visual asks of the host besides: its data as a matrix, rows that expand and collapse
/// ("Expand and collapse row headers"), and subtotals by its format switches ("Introduction to the
/// total and subtotal API", both on Microsoft Learn).
pub(super) fn capabilities(caps: &mut Value) {
    if let Some(m) = caps["dataViewMappings"][0].as_object_mut()
        && let Some(x) = m.remove("categorical")
    {
        m.insert("matrix".into(), x);
    }
    // (Power BI refuses a field past these: the most the visual draws, G984)
    let most = |n: usize| json!({"max": n});
    let (levels, values) = (
        bicraft_render::chart_pack::matrix::MAX_LEVELS,
        bicraft_render::chart_pack::matrix::MAX_VALUES,
    );
    caps["dataViewMappings"][0]["conditions"] =
        json!([{"Rows": most(levels), "Columns": most(levels), "Values": most(values)}]);
    // a click on the header of a value, or of the rows, sorts by it ("Sorting options for Power BI visuals", on Learn)
    caps["sorting"] = json!({"custom": {}});
    caps["drilldown"] = json!({"roles": ["Rows"]});
    caps["expandCollapse"] = json!({"roles": ["Rows"], "addDataViewFlags": {"defaultValue": true}});
    // the switches the API wants mapped, which no format pane shows ([`LEVELS`])
    caps["objects"][LEVELS] = json!({"displayName": "Subtotals by level", "properties": {
        "perRowLevel": {"displayName": "Rows", "type": {"bool": true}},
        "perColumnLevel": {"displayName": "Columns|matrix", "type": {"bool": true}},
        "levelSubtotalEnabled": {"displayName": "Show", "type": {"bool": true}},
        "rowSubtotalsType": {"displayName": "Position", "type": {"text": true}}
    }});
    let switch = |object: &str, property: &str, default: Value| json!({"propertyIdentifier": {"objectName": object, "propertyName": property}, "defaultValue": default});
    caps["subtotals"] = json!({"matrix": {
        "rowSubtotals": switch("subTotals", "rowSubtotals", json!(true)),
        "columnSubtotals": switch("subTotals", "columnSubtotals", json!(true)),
        "rowSubtotalsPerLevel": switch(LEVELS, "perRowLevel", json!(false)),
        "columnSubtotalsPerLevel": switch(LEVELS, "perColumnLevel", json!(false)),
        "levelSubtotalEnabled": switch(LEVELS, "levelSubtotalEnabled", json!(true)),
        "rowSubtotalsType": switch(LEVELS, "rowSubtotalsType", json!("Bottom")),
    }});
}
