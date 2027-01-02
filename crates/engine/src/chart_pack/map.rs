//! BIcraft Map (docs/formats/chart-pack.md "Map").
//!
//! Role: render map-visual

use std::fmt::Write as _;

use serde_json::{Value, json};

use bicraft_render::chart_pack::map::WITHIN;

use super::{Def, Object, Prop, PropKind, Role};

const fn role(name: &'static str, display: &'static str, kind: &'static str) -> Role {
    // (a location or a latitude and a longitude: the visual says which are missing)
    Role {
        name,
        kind,
        display,
        required: false,
    }
}

const fn prop(name: &'static str, display: &'static str, kind: PropKind, key: &'static str) -> Prop {
    Prop {
        name,
        display,
        kind,
        key,
    }
}

/// The switch of the packaged visual's pane that sets the plan with true areas.
pub(super) const FAIR: &str = "fairAreas";

pub(crate) const DEF: Def = Def {
    kind: "map",
    guid: "bicraftMap5C8E1A3D7F9B2C4E6A8D0F1B",
    name: "bicraftMap",
    display_name: "BIcraft Map",
    version: "2.7.0.0",
    description: "A map in four styles: bubbles, flows, colored areas or density, drawn from Natural Earth's outlines and GeoNames' places (CC BY 4.0) inside the visual, without any network access (BIcraft, docs/formats/chart-pack.md)",
    roles: &[
        role("location", "Location", "Grouping"),
        role("latitude", "Latitude", "Grouping"),
        role("longitude", "Longitude", "Grouping"),
        role("destination", "Destination", "Grouping"),
        role("legend", "Legend", "Grouping"),
        role(WITHIN, "Country, region", "Grouping"),
        role("value", "Value", "Measure"),
        super::TOOLTIPS,
    ],
    objects: &[
        super::STYLE,
        Object {
            name: "map",
            display: "Map",
            props: &[
                prop(
                    "style",
                    "Map style",
                    PropKind::Enum(&[
                        ("light", "Light"),
                        ("flows", "Flows"),
                        ("areas", "Colored areas"),
                        ("density", "Density"),
                    ]),
                    "mapStyle",
                ),
                prop(
                    "plan",
                    "World map",
                    PropKind::Enum(&[
                        ("mercator", "Familiar, as on the web"),
                        ("equalEarth", "Areas compared fairly"),
                        ("naturalEarth", "Balanced shapes and areas"),
                        ("globe", "Globe"),
                    ]),
                    "mapPlan",
                ),
                // (written by `shape_map.set_map`: `internal`)
                prop("outlines", "Outlines of your own", PropKind::LongText, "outlines"),
                // (one click in Power BI's pane, which the visual turns into the plan: `internal`)
                prop(FAIR, "Compare areas fairly", PropKind::Bool, "fairAreas"),
                prop(
                    "center",
                    "Center of the map",
                    PropKind::Enum(&[
                        ("auto", "Automatic"),
                        ("data", "On the data"),
                        ("africa", "Europe and Africa"),
                        ("americas", "Americas"),
                        ("pacific", "Asia and Pacific"),
                        ("custom", "At a longitude"),
                    ]),
                    "mapCenter",
                ),
                prop(
                    "centerLongitude",
                    "Center longitude",
                    PropKind::Numeric,
                    "centerLongitude",
                ),
                prop(
                    "centerLatitude",
                    "Center latitude (globe)",
                    PropKind::Numeric,
                    "centerLatitude",
                ),
                prop("color", "Color", PropKind::Fill, "markColor"),
                prop("landColor", "Land color", PropKind::Fill, "landColor"),
                prop("borderColor", "Border color", PropKind::Fill, "borderColor"),
                prop("seaColor", "Sea color", PropKind::Fill, "seaColor"),
                prop("buttons", "Zoom buttons", PropKind::Bool, "zoomButtons"),
            ],
        },
        Object {
            name: "bubbles",
            display: "Bubbles",
            props: &[
                prop("size", "Size (%)", PropKind::Numeric, "bubbleSize"),
                prop("opacity", "Opacity (%)", PropKind::Numeric, "bubbleOpacity"),
            ],
        },
        Object {
            name: "flows",
            display: "Flows",
            props: &[
                prop("origin", "Origin color", PropKind::Fill, "originColor"),
                prop(
                    "destination",
                    "Destination color",
                    PropKind::Fill,
                    "destinationColor",
                ),
                prop("width", "Largest width", PropKind::Numeric, "flowWidth"),
            ],
        },
        Object {
            name: "density",
            display: "Density",
            props: &[
                prop(
                    "look",
                    "Density style",
                    PropKind::Enum(&[
                        ("tiles", "World in tiles"),
                        ("dots", "Separate dots"),
                        ("halo", "Smooth halo"),
                    ]),
                    "densityLook",
                ),
                prop(
                    "ramp",
                    "Color scale",
                    PropKind::Enum(&[
                        ("theme", "Map color, pale to dark"),
                        ("two", "Two theme colors"),
                        ("warm", "Yellow to red"),
                        ("safe", "Safe for color blindness"),
                        ("custom", "My own colors"),
                    ]),
                    "densityRamp",
                ),
                prop("low", "Lowest value", PropKind::Fill, "densityLow"),
                prop(
                    "middle",
                    "Middle value (optional)",
                    PropKind::Fill,
                    "densityMiddle",
                ),
                prop("high", "Highest value", PropKind::Fill, "densityHigh"),
                prop(
                    "steps",
                    "Color steps (0: continuous)",
                    PropKind::Numeric,
                    "densitySteps",
                ),
                prop("size", "Cell size", PropKind::Numeric, "hexSize"),
                prop("reach", "Reach of the halo (px)", PropKind::Numeric, "haloReach"),
                prop(
                    "by",
                    "Color by",
                    PropKind::Enum(&[("sum", "Sum of the values"), ("count", "Number of points")]),
                    "densityBy",
                ),
            ],
        },
        Object {
            name: "labels",
            display: "Labels",
            props: &[
                prop("show", "Show", PropKind::Bool, "showLabels"),
                prop("fontSize", "Text size", PropKind::Numeric, "fontSize"),
                prop("values", "Show values", PropKind::Bool, "showValues"),
                prop("count", "Most labels", PropKind::Numeric, "labelCount"),
            ],
        },
        Object {
            name: "legend",
            display: "Legend",
            props: &super::LEGEND,
        },
    ],
    text: &["labels", "legend"],
    visual_ts: include_str!("map_visual.ts"),
    layout_ts: ("map.ts", include_str!("map.ts")),
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "select": [
                {"bind": {"to": "location"}}, {"bind": {"to": "latitude"}}, {"bind": {"to": "longitude"}},
                {"bind": {"to": "destination"}}, {"bind": {"to": "legend"}}, {"bind": {"to": WITHIN}}
            ],
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::map::MAX_ROWS}}
        },
        "values": {"select": [{"bind": {"to": "value"}}, {"bind": {"to": "tooltips"}}]}
    })
}

/// `text`, its letters that take more than one byte in a page's engine written `~` and their code (map_places.ts `spelled`).
fn spelled(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if u32::from(c) < 0x100 {
            out.push(c);
            continue;
        }
        for unit in c.encode_utf16(&mut [0; 2]) {
            let _ = write!(out, "~{unit:04x}");
        }
    }
    out
}

/// The map's other sources: its places, what it carries of Natural Earth, and its moves.
pub(super) fn add_sources(s: &mut std::collections::BTreeMap<String, String>) {
    let packed = bicraft_render::chart_pack::map_data::packed();
    // (a page's engine reads a long text in half the time when each of its letters takes one byte: the postal codes and the
    // smaller towns, looked for apart, are texts of their own, the few wider letters of the towns spelled out)
    let (packed, towns) = packed.rsplit_once("\n\n").unwrap_or((packed, ""));
    let (places, postals) = packed.rsplit_once("\n\n").unwrap_or((packed, ""));
    let quoted = |t: &str| serde_json::to_string(t).unwrap_or_default();
    let (places, postals, towns) = (quoted(places), quoted(postals), quoted(&spelled(towns)));
    s.insert(
        "src/map_data.ts".into(),
        format!(
            "// Natural Earth's outlines and places (public domain), made lighter, GeoNames' smaller towns and\n\
             // postal codes (https://www.geonames.org/, CC BY 4.0), cut and rounded, written by BIcraft\n\
             // (crates/render/src/chart_pack/map_data.rs), read by ./map_places.\n\
             \"use strict\";\n\nexport const MAP_DATA = {places};\nexport const MAP_POSTALS = {postals};\n\
             export const MAP_TOWNS = {towns};\n"
        ),
    );
    for (name, text) in [
        ("map_places.ts", include_str!("map_places.ts")),
        ("map_own.ts", include_str!("map_own.ts")),
        ("map_moves.ts", include_str!("map_moves.ts")),
        ("map_plan.ts", include_str!("map_plan.ts")),
        ("map_density.ts", include_str!("map_density.ts")),
    ] {
        s.insert(format!("src/{name}"), text.to_string());
    }
}
