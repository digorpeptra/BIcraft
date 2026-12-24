//! Format visual › Visual › Style presets, on a table or a matrix: ready-made looks (header, bands,
//! row spacing) in one `visual.format`, one undo step. A preset sets or removes every property the
//! presets use, so one replaces another and Default takes them all away; the other properties of
//! the visual stay. The colours are the theme's, lighter or darker, so a preset follows the theme.
//! The looks are BIcraft's own: each is plain formatting, not a preset name of Power BI Desktop's.
//!
//! Role: edit visual theme (ui)

use serde_json::{Value, json};

use crate::i18n::Lang;

/// A look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preset {
    Default,
    StrongHeader,
    Banded,
    StrongBanded,
    Compact,
    Spacious,
}

pub const ALL: [Preset; 6] = [
    Preset::Default,
    Preset::StrongHeader,
    Preset::Banded,
    Preset::StrongBanded,
    Preset::Compact,
    Preset::Spacious,
];

/// The visual types that take the presets.
pub fn takes(vtype: &str) -> bool {
    matches!(vtype, "tableEx" | "pivotTable")
}

/// A theme colour (0 the background, 1 the text), lighter or darker by `percent`.
fn theme_color(id: u8, percent: f64) -> Value {
    json!({"solid": {"color": {"expr": {"ThemeDataColor": {"ColorId": id, "Percent": percent}}}}})
}

impl Preset {
    pub fn label(self, l: Lang) -> &'static str {
        match self {
            Preset::Default => l.t("Default", "Par défaut"),
            Preset::StrongHeader => l.t("Strong header", "En-tête marqué"),
            Preset::Banded => l.t("Banded rows", "Lignes alternées"),
            Preset::StrongBanded => l.t("Strong header, banded rows", "En-tête marqué, lignes alternées"),
            Preset::Compact => l.t("Compact rows", "Lignes serrées"),
            Preset::Spacious => l.t("Spacious rows", "Lignes espacées"),
        }
    }

    /// `visual.format`'s `objects`: every property a preset sets, `null` for those this one
    /// leaves to the theme.
    pub fn objects(self) -> Value {
        let header = matches!(self, Preset::StrongHeader | Preset::StrongBanded);
        let banded = matches!(self, Preset::Banded | Preset::StrongBanded);
        let when = |on: bool, v: Value| if on { v } else { Value::Null };
        let padding = match self {
            Preset::Compact => json!(0),
            Preset::Spacious => json!(8),
            _ => Value::Null,
        };
        let set = |object: &str, property: &str, value: Value| json!({"object": object, "property": property, "value": value});
        json!([
            set("columnHeaders", "bold", when(header, json!(true))),
            // the theme's text colour under its background colour: the contrast of the page's text
            set("columnHeaders", "fontColor", when(header, theme_color(0, 0.0))),
            set("columnHeaders", "backColor", when(header, theme_color(1, 0.0))),
            set("values", "backColorPrimary", when(banded, theme_color(0, 0.0))),
            set(
                "values",
                "backColorSecondary",
                when(banded, theme_color(0, -0.05))
            ),
            set("grid", "rowPadding", padding),
        ])
    }
}
