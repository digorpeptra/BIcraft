//! The look of Desktop's Fluent 2 base themes (`Fluent2-…`) for a report that names one without
//! carrying its file, as BIcraft's new reports do.
//!
//! Role: create theme (desktop-compatible)
//!
//! The values are BIcraft's own measurements of what Power BI Desktop 2.160.1233.0 drew for a
//! synthetic report naming `Fluent2-CY26SU11` (docs/render.md, "Fluent 2 base theme"), written in
//! the public report-theme schema's shape so the ordinary theme pipeline applies them; no theme
//! file is copied. A report that carries the theme file is drawn from the file instead.

use serde_json::{Value, json};

/// Whether a base theme name is one of Desktop's Fluent 2 themes.
pub(crate) fn is_fluent2(name: &str) -> bool {
    name.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("fluent2"))
}

fn solid(c: &str) -> Value {
    json!({"solid": {"color": c}})
}

/// The measured values, as a theme document (sizes in points: Desktop drew 20 px titles, 16 px
/// subtitles, 12 px axis and legend labels, 14 px table text, a 28 px card value over a 16.8 px
/// label; a legend under the plot without its title; table rows all white).
pub(crate) fn doc() -> Value {
    let text = "#242424";
    let secondary = "#616161";
    json!({
        "foreground": text,
        "background": "#FFFFFF",
        "textClasses": {
            "title": {"fontFace": "Segoe UI", "fontSize": 15, "color": text},
        },
        "visualStyles": {
            "*": {"*": {
                "title": [{"fontSize": 15, "fontColor": solid(text), "bold": false}],
                "subTitle": [{"show": true, "fontSize": 12, "fontColor": solid(secondary)}],
                "background": [{"show": true, "color": solid("#FFFFFF"), "transparency": 0}],
                "border": [{"show": true, "color": solid("#E6E6E6"), "radius": 8}],
                "padding": [{"top": 14, "bottom": 16, "left": 16, "right": 16}],
                "categoryAxis": [{"labelColor": solid(secondary), "gridlineColor": solid("#F0F0F0")}],
                "valueAxis": [{"labelColor": solid(secondary), "gridlineColor": solid("#F0F0F0")}],
                "legend": [{"labelColor": solid(secondary), "position": "Bottom", "showTitle": false}],
            }},
            "page": {"*": {
                "background": [{"color": solid("#F7F7F7"), "transparency": 0}],
            }},
            "card": {"*": {
                "labels": [{"fontSize": 21, "color": solid(text), "fontFamily": "Segoe UI Semibold"}],
                "categoryLabels": [{"fontSize": 12.6, "color": solid(secondary)}],
            }},
            "tableEx": {"*": {
                "columnHeaders": [{"fontColor": solid(text), "backColor": solid("#FFFFFF"), "fontSize": 10.5}],
                "values": [{
                    "fontColorPrimary": solid(text), "backColorPrimary": solid("#FFFFFF"),
                    "fontColorSecondary": solid(text), "backColorSecondary": solid("#FFFFFF"),
                    "fontSize": 10.5,
                }],
                "total": [{"fontColor": solid(text), "backColor": solid("#FFFFFF"), "fontSize": 10.5}],
            }},
            "slicer": {"*": {
                "background": [{"show": false}],
                "border": [{"show": false}],
                "padding": [{"top": 0, "bottom": 0, "left": 0, "right": 0}],
                "header": [{"fontColor": solid(text), "textSize": 12}],
                "items": [{"fontColor": solid(text), "textSize": 12.6}],
            }},
            "textbox": {"*": {
                "background": [{"show": false}],
                "border": [{"show": false}],
            }},
        },
    })
}
