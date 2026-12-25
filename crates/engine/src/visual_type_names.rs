//! The visual types people write: `matrix`, `table`, `column chart`, `donut`, for the names the
//! files hold (`pivotTable`, `tableEx`, `columnChart`, `donutChart`).
//!
//! Role: resolve visual

use std::borrow::Cow;

use crate::report::KNOWN_VISUAL_TYPES;

/// Names without spaces, signs and case, for the type each one is in a file. A name that is a
/// type once written so (`linechart`) needs no row.
const ALIASES: &[(&str, &str)] = &[
    ("table", "tableEx"),
    ("matrix", "pivotTable"),
    ("bar", "barChart"),
    ("stackedbar", "barChart"),
    ("stackedbarchart", "barChart"),
    ("clusteredbar", "clusteredBarChart"),
    ("column", "columnChart"),
    ("stackedcolumn", "columnChart"),
    ("stackedcolumnchart", "columnChart"),
    ("clusteredcolumn", "clusteredColumnChart"),
    ("line", "lineChart"),
    ("area", "areaChart"),
    ("stackedarea", "stackedAreaChart"),
    ("pie", "pieChart"),
    ("donut", "donutChart"),
    ("doughnut", "donutChart"),
    ("doughnutchart", "donutChart"),
    ("scatter", "scatterChart"),
    ("scatterplot", "scatterChart"),
    ("waterfall", "waterfallChart"),
    ("ribbon", "ribbonChart"),
    ("funnelchart", "funnel"),
    ("gantt", "ganttChart"),
    ("lineandclusteredcolumnchart", "lineClusteredColumnComboChart"),
    ("lineandstackedcolumnchart", "lineStackedColumnComboChart"),
    ("newcard", "cardVisual"),
    ("decompositiontree", "decompositionTreeVisual"),
    ("keyinfluencers", "keyDriversVisual"),
];

fn squeezed(text: &str) -> String {
    text.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// The type `text` names, or `text` itself when it names none (a custom visual's, a typing error).
/// `installed`: whether the report has a custom visual of exactly that name, which then wins.
pub(crate) fn resolve(text: &str, installed: impl FnOnce(&str) -> bool) -> Cow<'_, str> {
    if KNOWN_VISUAL_TYPES.contains(&text) || installed(text) {
        return Cow::Borrowed(text);
    }
    let key = squeezed(text);
    KNOWN_VISUAL_TYPES
        .iter()
        .find(|t| t.eq_ignore_ascii_case(&key))
        .or_else(|| ALIASES.iter().find(|(a, _)| *a == key).map(|(_, t)| t))
        .map_or(Cow::Borrowed(text), |t| Cow::Borrowed(*t))
}

/// What a new visual of a type BIcraft does not know is told.
pub(crate) fn unknown_type(text: &str) -> String {
    let hint = bicraft_visuals::suggest(text, KNOWN_VISUAL_TYPES.iter().copied())
        .map(|t| format!("; did you mean `{t}`?"))
        .unwrap_or_default();
    format!(
        "`{text}` is not a built-in visual type; it must be a custom visual installed in the report{hint}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everyday_names_are_types_of_the_files() {
        for (alias, t) in ALIASES {
            assert!(KNOWN_VISUAL_TYPES.contains(t), "{alias}: {t}");
        }
        let of = |t| resolve(t, |_| false).into_owned();
        assert_eq!(of("Column chart"), "columnChart");
        assert_eq!(of("text box"), "textbox");
        assert_eq!(of("matrix"), "pivotTable");
        // a custom visual of the report keeps its name; an unknown one is left as written
        assert_eq!(resolve("table", |_| true), "table");
        assert_eq!(of("myVisual1234"), "myVisual1234");
    }
}
