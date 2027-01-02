//! The look of Desktop's Fluent 2 base themes (`Fluent2-…`) for a report that names one without
//! carrying its file, as BIcraft's new reports do.
//!
//! Role: create theme (desktop-compatible)
//!
//! The values are BIcraft's own measurements of what Power BI Desktop 2.160.1233.0 drew for a
//! synthetic report naming `Fluent2-CY26SU11` (docs/dev/render.md, "The Fluent 2 look"), written in
//! the public report-theme schema's shape so the ordinary theme pipeline applies them; no theme
//! file is copied. A report that carries the theme file is drawn from the file instead.

use serde_json::{Map, Value, json};

/// Whether a base theme name is one of Desktop's Fluent 2 themes.
pub(crate) fn is_fluent2(name: &str) -> bool {
    name.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("fluent2"))
}

fn solid(c: &str) -> Value {
    json!({"solid": {"color": c}})
}

/// `light`, a colour measured on Desktop's white, or on a dark background the step `far` from it towards the
/// text colour (BIcraft's choice: a dark theme that leaves these colours out was not seen in Desktop).
fn on(back: &str, text: &str, light: &str, far: f64) -> String {
    use bicraft_render::look::{contrast, mix};
    if contrast(back, "#FFFFFF") < contrast(back, "#000000") {
        return light.into();
    }
    mix(back, text, far)
}

/// The measured values, as a theme document (sizes in points: Desktop drew 20 px titles, 16 px
/// subtitles, 12 px axis and legend labels, 14 px table text, a 28 px card value over a 16.8 px
/// label; a legend under the plot without its title; table rows all white; line charts smooth).
///
/// Its texts and grids take the structural colour classes the report's theme files set
/// (`classes`: theme key → colour) and the `title` text class's colour, as Microsoft Learn's
/// "Create custom report themes" ties them (docs/dev/render.md, "Theme colour classes"); the
/// measured colours stand in for the classes no file sets: `foreground` #242424 (titles, table,
/// card and slicer text), `foregroundNeutralSecondary` #616161 (axis and legend labels,
/// subtitles), `foregroundNeutralTertiary` (card category labels, the secondary colour when
/// unset), `backgroundLight` #F0F0F0 (gridlines), `background` #FFFFFF (table rows and headers).
pub(crate) fn doc(classes: &Map<String, Value>, title: Option<&str>) -> Value {
    let class = |key: &str| classes.get(key).and_then(Value::as_str);
    let text = class("foreground").unwrap_or("#242424");
    let back = class("background").unwrap_or("#FFFFFF");
    // (on a dark background: quiet gridlines and frames, and labels that read)
    let (second, quiet) = (on(back, text, "#616161", 0.75), on(back, text, "#F0F0F0", 0.1));
    let secondary = class("foregroundNeutralSecondary").unwrap_or(&second);
    let light = class("backgroundLight").unwrap_or(&quiet);
    let tertiary = class("foregroundNeutralTertiary").unwrap_or(secondary);
    let title = title.unwrap_or(text);
    let frame = on(back, text, "#E6E6E6", 0.12);
    let mut doc = json!({
        "foreground": text,
        "background": back,
        // the sentiment colours: a met KPI's value and its trend area, a waterfall's increases
        // and decreases (Desktop 2.161.732.0, docs/dev/render.md "The Fluent 2 look")
        "good": "#9FD89F",
        "bad": "#EEACB2",
        "textClasses": {
            "title": {"fontFace": "Segoe UI", "fontSize": 15, "color": title},
        },
        "visualStyles": {
            "*": {"*": {
                "title": [{"fontSize": 15, "fontColor": solid(title), "bold": false}],
                "subTitle": [{"show": true, "fontSize": 12, "fontColor": solid(secondary)}],
                "background": [{"show": true, "color": solid("#FFFFFF"), "transparency": 0}],
                "border": [{"show": true, "color": solid(&frame), "radius": 8}],
                "padding": [{"top": 14, "bottom": 16, "left": 16, "right": 16}],
                "categoryAxis": [{"labelColor": solid(secondary), "gridlineColor": solid(light)}],
                "valueAxis": [{"labelColor": solid(secondary), "gridlineColor": solid(light)}],
                "legend": [{"labelColor": solid(secondary), "position": "Bottom", "showTitle": false}],
            }},
            "page": {"*": {
                "background": [{"color": solid("#F7F7F7"), "transparency": 0}],
            }},
            "card": {"*": {
                "labels": [{"fontSize": 21, "color": solid(text), "fontFamily": "Segoe UI Semibold"}],
                "categoryLabels": [{"fontSize": 12.6, "color": solid(tertiary)}],
            }},
            "tableEx": {"*": {
                "columnHeaders": [{"fontColor": solid(text), "backColor": solid(back), "fontSize": 10.5, "bold": false}],
                "values": [{
                    "fontColorPrimary": solid(text), "backColorPrimary": solid(back),
                    "fontColorSecondary": solid(text), "backColorSecondary": solid(back),
                    "fontSize": 10.5,
                }],
                "total": [{"fontColor": solid(text), "backColor": solid(back), "fontSize": 10.5}],
            }},
            // matrices as tables: a regular 14 px header, rows without banding, and the row
            // headers' +/- icons (Desktop 2.161.732.0; docs/dev/render.md "Line shapes, tables and slicers under
            // Fluent 2")
            "pivotTable": {"*": {
                "columnHeaders": [{"fontColor": solid(text), "backColor": solid(back), "fontSize": 10.5, "bold": false}],
                "rowHeaders": [{
                    "fontColor": solid(text), "backColor": solid(back), "fontSize": 10.5,
                    "showExpandCollapseButtons": true,
                }],
                "values": [{
                    "fontColorPrimary": solid(text), "backColorPrimary": solid(back),
                    "fontColorSecondary": solid(text), "backColorSecondary": solid(back),
                    "fontSize": 10.5,
                }],
                "total": [{"fontColor": solid(text), "backColor": solid(back), "fontSize": 10.5}],
            }},
            "slicer": {"*": {
                "background": [{"show": false}],
                "border": [{"show": false}],
                "padding": [{"top": 0, "bottom": 0, "left": 0, "right": 0}],
                "header": [{"fontColor": solid(text), "textSize": 12}],
                "items": [{"fontColor": solid(text), "textSize": 12.6}],
            }},
            "lineChart": {"*": {
                // 3 px at every page zoom (Desktop 2.161.732.0, docs/dev/render.md "Lines and areas")
                "lineStyles": [{"lineChartType": "smooth", "strokeWidth": 3}],
            }},
            // the areas' and the combos' lines too (Desktop 2.161.732.0, docs/dev/render.md "Lines and areas")
            "areaChart": {"*": {
                "lineStyles": [{"lineChartType": "smooth", "strokeWidth": 3}],
            }},
            "stackedAreaChart": {"*": {
                "lineStyles": [{"lineChartType": "smooth", "strokeWidth": 3}],
            }},
            "hundredPercentStackedAreaChart": {"*": {
                "lineStyles": [{"lineChartType": "smooth", "strokeWidth": 3}],
            }},
            "lineClusteredColumnComboChart": {"*": {
                "lineStyles": [{"lineChartType": "smooth", "strokeWidth": 3}],
                "categoryAxis": [{"innerPadding": 50}],
            }},
            "lineStackedColumnComboChart": {"*": {
                "lineStyles": [{"lineChartType": "smooth", "strokeWidth": 3}],
                "categoryAxis": [{"innerPadding": 50}],
            }},
        },
    });
    // the other visual types' styles, in a second document (one is too deep for `json!`)
    if let (Some(styles), Value::Object(more)) = (
        doc.get_mut("visualStyles").and_then(Value::as_object_mut),
        visual_styles(),
    ) {
        styles.extend(more);
    }
    doc
}

/// What the base theme gives BIcraft's own visuals, as a `visualStyles` document: the settings Power BI Desktop
/// 2.161.851.0 handed them in reports of ours (G1490, docs/formats/visual-identity.md "Over the base theme"). `styles`
/// is [`doc`]'s, which has the colours; its legend's colour was not handed, and the sizes came as texts, which the
/// visuals leave aside.
pub(crate) fn passed(styles: &Value) -> Value {
    let of = |object: &str, prop: &str| {
        styles
            .pointer(&format!("/*/*/{object}/0/{prop}"))
            .cloned()
            .unwrap_or_default()
    };
    json!({"*": {"*": {
        "categoryAxis": [{"labelColor": of("categoryAxis", "labelColor"), "showAxisTitle": false}],
        "valueAxis": [{
            "labelColor": of("valueAxis", "labelColor"),
            "gridlineColor": of("valueAxis", "gridlineColor"),
            "gridlineStyle": "solid",
            "showAxisTitle": false,
        }],
        "legend": [{"position": "Bottom", "showTitle": false}],
        "plotArea": [{"transparency": 0}],
    }}})
}

/// The measured styles of charts, part-of-whole visuals, matrices, shapes, buttons, text boxes
/// and page navigators (`visualStyles` entries by visual type).
fn visual_styles() -> Value {
    json!({
            // columns and bars: a category gap of half the band (Desktop 2.161.732.0 on 3 to 6
            // categories, docs/dev/render.md "Bar width and category gap"); the bars' width is the
            // renderer's (`axes::Bands::laid`)
            "clusteredColumnChart": {"*": {"categoryAxis": [{"innerPadding": 50}]}},
            "columnChart": {"*": {"categoryAxis": [{"innerPadding": 50}]}},
            "hundredPercentStackedColumnChart": {"*": {"categoryAxis": [{"innerPadding": 50}]}},
            "clusteredBarChart": {"*": {"categoryAxis": [{"innerPadding": 50}]}},
            "barChart": {"*": {"categoryAxis": [{"innerPadding": 50}]}},
            "hundredPercentStackedBarChart": {"*": {"categoryAxis": [{"innerPadding": 50}]}},
            "waterfallChart": {"*": {"categoryAxis": [{"innerPadding": 50}]}},
            // pies and donuts: a legend at the right in 14 px text, labels "value (percent)", the
            // donut's hole 80 % of its radius (Desktop 2.161.732.0; docs/dev/render.md "Pie and donut, and their
            // labels")
            "pieChart": {"*": {
                "legend": [{"show": true, "position": "Right", "fontSize": 10.5}],
                "labels": [{"labelStyle": "Data value, percent of total"}],
            }},
            // treemaps: a legend under the tiles, 14 px (Desktop 2.161.732.0; docs/dev/render.md "Funnel and treemap")
            "treemap": {"*": {
                "legend": [{"show": true, "fontSize": 10.5}],
            }},
            "donutChart": {"*": {
                "legend": [{"show": true, "position": "Right", "fontSize": 10.5}],
                "labels": [{"labelStyle": "Data value, percent of total"}],
                "slices": [{"innerRadiusRatio": 80}],
            }},
            // shapes and buttons: no frame, the shape or button filling the visual's box; a
            // button filled #0E71CC (the first data colour, #118DFF, darkened by 20 %) with white
            // text and icon (Desktop 2.161.732.0)
            "shape": {"*": {
                "background": [{"show": false}],
                "border": [{"show": false}],
                "padding": [{"top": 0, "bottom": 0, "left": 0, "right": 0}],
            }},
            "actionButton": {"*": {
                "background": [{"show": false}],
                "border": [{"show": false}],
                "padding": [{"top": 0, "bottom": 0, "left": 0, "right": 0}],
                "fill": [{"show": true, "fillColor": solid("#0E71CC")}],
                "text": [{"fontColor": solid("#FFFFFF")}],
            }},
            // the new card: no frame round the visual, its tiles framed instead (Desktop
            // 2.161.732.0; the tiles are the renderer's, `bodies::card_new_body`)
            "cardVisual": {"*": {
                "background": [{"show": false}],
                "border": [{"show": false}],
                "padding": [{"top": 0, "bottom": 0, "left": 0, "right": 0}],
            }},
            "textbox": {"*": {
                "background": [{"show": false}],
                "border": [{"show": false}],
            }},
            // no frame: the buttons start at the visual's edge (Desktop 2.161.732.0); their
            // colours are the renderer's Fluent 2 navigator defaults (`bodies::nav_buttons`)
            "pageNavigator": {"*": {
                "background": [{"show": false}],
                "border": [{"show": false}],
                "padding": [{"top": 0, "bottom": 0, "left": 0, "right": 0}],
            }},
    })
}
