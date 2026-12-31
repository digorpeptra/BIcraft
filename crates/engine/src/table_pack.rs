//! BIcraft's table pack (docs/formats/table-pack.md, G274): the custom visuals that read as the
//! built-in card, slicers and matrix do, from left to right or from right to left. They are
//! visuals of the chart pack's registry (`crate::chart_pack::VISUALS`) with sources of their own
//! (`table_pack/*.ts`: each layout, its `IVisual` class, and what they share, `parts.ts` and
//! `host.ts`), over the pack's kit and BIcraft's visual runtime, whose catalogue has their words.
//!
//! Role: create visual

use std::collections::BTreeMap;

use serde_json::Value;

use crate::chart_pack::{Object, Prop, PropKind};

pub(crate) mod card;
pub(crate) mod matrix;
pub(crate) mod slicer;

/// The kinds of the pack.
const KINDS: &[&str] = &["card", "slicer", "matrix"];

/// The sources its visuals share.
const SHARED: &[(&str, &str)] = &[
    ("parts.ts", include_str!("table_pack/parts.ts")),
    ("host.ts", include_str!("table_pack/host.ts")),
];

/// The layouts, for the golden tests.
const LAYOUTS: &[(&str, &str)] = &[
    ("layouts.ts", include_str!("table_pack/layouts.ts")),
    card::LAYOUT,
    card::RANKING,
    slicer::LAYOUT,
    matrix::LAYOUT,
];

/// Whether the visual of kind `kind` is one of the pack.
pub(crate) fn has(kind: &str) -> bool {
    KINDS.contains(&kind)
}

/// What the visual of kind `kind` declares besides what every visual of the pack does.
pub(crate) fn capabilities(kind: &str, caps: &mut Value) {
    match kind {
        "slicer" => slicer::capabilities(caps),
        "matrix" => matrix::capabilities(caps),
        _ => {}
    }
}

/// The style sheet the pack's visuals add to the chart pack's.
pub(crate) const CSS: &str = include_str!("table_pack/table.css");

/// Adds the sources its visuals share.
pub(crate) fn add_sources(s: &mut BTreeMap<String, String>) {
    for (name, text) in SHARED {
        s.insert(format!("src/{name}"), (*text).to_string());
    }
}

/// Adds what a chart of the chart pack that scrolls shares with them: the scroll bars.
pub(crate) fn add_scroll_sources(s: &mut BTreeMap<String, String>) {
    for (name, text) in SHARED.iter().filter(|(name, _)| *name != "host.ts") {
        s.insert(format!("src/{name}"), (*text).to_string());
    }
}

/// Every layout of the pack bundled into one script whose value is the module's exports
/// (`layout(kind, input, w, h)`); the golden tests run it under Node.
pub fn layout_script() -> Result<String, String> {
    let mut files = BTreeMap::new();
    for (name, text) in LAYOUTS {
        files.insert(format!("src/{name}"), (*text).to_string());
    }
    add_sources(&mut files);
    files.insert("src/kit.ts".to_string(), crate::chart_pack::KIT_TS.to_string());
    files.insert("src/spec.ts".to_string(), crate::spec_visual::SPEC_TS.to_string());
    crate::visual_runtime::add_sources(&mut files, "");
    bicraft_tsbuild::bundle(&files, "src/layouts.ts").map(|o| o.js)
}

/// A `fill` property.
pub(crate) const fn fill(name: &'static str, display: &'static str, key: &'static str) -> Prop {
    Prop {
        name,
        display,
        kind: PropKind::Fill,
        key,
    }
}

/// A `bool` property.
const fn switch(name: &'static str, display: &'static str, key: &'static str) -> Prop {
    Prop {
        name,
        display,
        kind: PropKind::Bool,
        key,
    }
}

/// A drop-down property.
const fn choice(
    name: &'static str,
    display: &'static str,
    items: &'static [(&'static str, &'static str)],
    key: &'static str,
) -> Prop {
    Prop {
        name,
        display,
        kind: PropKind::Enum(items),
        key,
    }
}

/// A `numeric` property.
const fn numeric(name: &'static str, display: &'static str, key: &'static str) -> Prop {
    Prop {
        name,
        display,
        kind: PropKind::Numeric,
        key,
    }
}

/// A text's font family.
pub(crate) const fn family(key: &'static str) -> Prop {
    Prop {
        name: "fontFamily",
        display: "Font",
        kind: PropKind::FontFamily,
        key,
    }
}

/// A text's size.
pub(crate) const fn size(key: &'static str) -> Prop {
    Prop {
        name: "fontSize",
        display: "Text size",
        kind: PropKind::FontSize,
        key,
    }
}

/// Whether a text is bold, in italics or underlined.
const fn bold(key: &'static str) -> Prop {
    switch("bold", "Bold text", key)
}
const fn italic(key: &'static str) -> Prop {
    switch("italic", "Italic text", key)
}
const fn underline(key: &'static str) -> Prop {
    switch("underline", "Underlined text", key)
}

/// Where a text stands on its line, in the reading direction.
const ALIGN: &[(&str, &str)] = &[("start", "Start"), ("center", "Center"), ("end", "End")];

/// The same with the visual's own place, which each kind of text has, first.
const ALIGN_AUTO: &[(&str, &str)] = &[
    ("auto", "Automatic"),
    ("start", "Start"),
    ("center", "Center"),
    ("end", "End"),
];

/// The title card of the slicer and the matrix.
const HEADING: Object = Object {
    name: "heading",
    display: "Title",
    props: &[
        switch("show", "Show", "headingShow"),
        Prop {
            name: "text",
            display: "Text",
            kind: PropKind::Text,
            key: "headingText",
        },
        family("headingFamily"),
        size("headingSize"),
        bold("headingBold"),
        italic("headingItalic"),
        underline("headingUnderline"),
        fill("color", "Color", "headingColor"),
    ],
};
