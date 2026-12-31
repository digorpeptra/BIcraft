//! BIcraft Org Chart (docs/formats/chart-pack.md "Organization chart").

use serde_json::{Value, json};

use super::{Def, Object, Prop, PropKind, Role};

pub(crate) const DEF: Def = Def {
    kind: "org",
    guid: "bicraftOrgChart3C8E1A6F2D4B9E7A5C1F0D2B",
    name: "bicraftOrgChart",
    display_name: "BIcraft Org Chart",
    version: "2.4.0.0",
    description: "An organization or hierarchy chart from id and parent id columns, drawn as a tidy tree with collapsible nodes (BIcraft, docs/formats/chart-pack.md)",
    roles: &[
        Role {
            name: "id",
            kind: "Grouping",
            display: "Id",
            required: true,
        },
        Role {
            name: "parent",
            kind: "Grouping",
            display: "Parent id",
            required: true,
        },
        Role {
            name: "label",
            kind: "Grouping",
            display: "Label",
            required: false,
        },
        Role {
            name: "value",
            kind: "Measure",
            display: "Value",
            required: false,
        },
        // a picture per node: a `data:image/…;base64,` URL is drawn in Power BI, any other text
        // a placeholder (docs/formats/chart-pack.md "Organization chart", "Images")
        Role {
            name: "image",
            kind: "Grouping",
            display: "Image URL",
            required: false,
        },
    ],
    objects: &[
        super::STYLE,
        Object {
            name: "nodes",
            display: "Nodes",
            props: &[
                Prop {
                    name: "fill",
                    display: "Color",
                    kind: PropKind::Fill,
                    key: "color",
                },
                Prop {
                    name: "fontColor",
                    display: "Text color",
                    kind: PropKind::Fill,
                    key: "textColor",
                },
                Prop {
                    name: "fontSize",
                    display: "Text size",
                    kind: PropKind::Numeric,
                    key: "fontSize",
                },
                Prop {
                    name: "showValues",
                    display: "Show values",
                    kind: PropKind::Bool,
                    key: "showValues",
                },
            ],
        },
        Object {
            name: "tree",
            display: "Tree",
            props: &[
                Prop {
                    name: "levels",
                    display: "Open levels (0: all)",
                    kind: PropKind::Numeric,
                    key: "levels",
                },
                Prop {
                    name: "toggled",
                    display: "Collapsed or expanded nodes",
                    kind: PropKind::TextList,
                    key: "toggled",
                },
                Prop {
                    name: "compact",
                    display: "Compact tree",
                    kind: PropKind::Bool,
                    key: "compact",
                },
                // `leftToRight`, the switch before it (kept: a report may have it), when it is not set
                Prop {
                    name: "direction",
                    display: "Tree direction",
                    kind: PropKind::Enum(&[
                        ("auto", "Automatic"),
                        ("down", "Top to bottom"),
                        ("across", "Left to right"),
                    ]),
                    key: "treeDirection",
                },
                Prop {
                    name: "leftToRight",
                    display: "Left to right",
                    kind: PropKind::Bool,
                    key: "leftToRight",
                },
                Prop {
                    name: "buttonColor",
                    display: "Button color",
                    kind: PropKind::Fill,
                    key: "toggleColor",
                },
                Prop {
                    name: "buttonSign",
                    display: "Button sign color",
                    kind: PropKind::Fill,
                    key: "toggleInk",
                },
            ],
        },
        Object {
            name: "links",
            display: "Connector lines",
            props: &[
                Prop {
                    name: "color",
                    display: "Color",
                    kind: PropKind::Fill,
                    key: "linkColor",
                },
                Prop {
                    name: "width",
                    display: "Width",
                    kind: PropKind::Numeric,
                    key: "linkWidth",
                },
            ],
        },
        super::OUTLINE,
    ],
    text: &["labels"],
    visual_ts: include_str!("org_visual.ts"),
    layout_ts: ("org.ts", include_str!("org.ts")),
    categorical,
};

fn categorical() -> Value {
    json!({
        "categories": {
            "select": [{"bind": {"to": "id"}}, {"bind": {"to": "parent"}}, {"bind": {"to": "label"}}, {"bind": {"to": "image"}}],
            "dataReductionAlgorithm": {"top": {"count": bicraft_render::chart_pack::org::MAX_ROWS}}
        },
        "values": {"select": [{"bind": {"to": "value"}}]}
    })
}
