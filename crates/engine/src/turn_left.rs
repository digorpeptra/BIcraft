//! What Power BI Desktop leaves from left to right in a report written turned for it (G256 stage
//! 2), visual by visual: the parts it has no setting for (`docs/formats/reading-direction.md`) and,
//! where one exists, the visual that turns. A save gives the list, as does
//! `report.turn_for_desktop`.
//!
//! Role: describe visual (desktop-compatible)

use bicraft_model::SemanticModel;
use bicraft_report::{FieldRef, Page, Report, Visual};
use serde_json::{Value, json};

use crate::Session;
use crate::turn_rules as rules;

/// Most visuals the warnings of a save name one by one; `not_turned` has more.
const MAX_NAMED: usize = 20;
/// Most visuals `not_turned` lists.
const MAX_LISTED: usize = 1000;

/// A visual read from right to left of which something stays.
pub(crate) struct Left {
    page: String,
    visual: String,
    kind: String,
    title: Option<String>,
    /// Whether its whole body stays, or an order in it.
    body: bool,
    stays: Vec<&'static str>,
    instead: Option<&'static str>,
}

const MATRIX: &str = "BIcraft Matrix, which reads from right to left";
const SLICER: &str = "the list slicer, or BIcraft List slicer, which read from right to left";
const CARD: &str = "the new card, or BIcraft Card, which read from right to left";

/// The body of a visual of type `t` that Desktop cannot turn, and what can be used instead.
fn whole(t: &str) -> Option<(&'static str, Option<&'static str>)> {
    Some(match t {
        "pivotTable" => (
            "the row headers at the left, the order of the columns and the grand total at the right",
            Some(MATRIX),
        ),
        "slicer" => ("everything but a title the author wrote", Some(SLICER)),
        "card" | "multiRowCard" => ("everything but a title the author wrote", Some(CARD)),
        "advancedSlicerVisual" => (
            "the order of the buttons",
            Some("BIcraft List slicer, as buttons"),
        ),
        "waterfallChart" => ("the order of the steps", None),
        "treemap" => ("the order of the tiles", None),
        // turned in part or whole by their rules
        "tableEx"
        | "listSlicer"
        | "cardVisual"
        | "pieChart"
        | "donutChart"
        | "scatterChart"
        | "barChart"
        | "clusteredBarChart"
        | "hundredPercentStackedBarChart"
        | "clusteredColumnChart"
        | "columnChart"
        | "hundredPercentStackedColumnChart"
        | "lineChart"
        | "areaChart"
        | "stackedAreaChart"
        | "hundredPercentStackedAreaChart"
        | "ribbonChart"
        | "lineStackedColumnComboChart"
        | "lineClusteredColumnComboChart"
        | "textbox" => return None,
        // drawn from left to right by BIcraft too: a map, a time line
        "map" | "filledMap" | "shapeMap" | "azureMap" | "ganttChart" | "bookmarkNavigator"
        | "pageNavigator" => {
            return None;
        }
        _ if rules::own(t) || crate::direction::same_both_ways(t) => return None,
        _ => ("everything but its title", None),
    })
}

/// Whether Desktop leaves the body of `v`, or an order in it, from left to right.
pub(crate) fn body_stays(v: &Visual) -> bool {
    v.visual_type.as_deref().and_then(whole).is_some()
}

/// The parts of a visual that stay while the rest is turned.
fn parts(v: &Visual, model: Option<&SemanticModel>) -> Vec<&'static str> {
    let mut out = Vec::new();
    let t = v.visual_type.as_deref().unwrap_or("");
    if rules::legend(v) {
        out.push(if matches!(t, "pieChart" | "donutChart") {
            "in the legend, the mark at the left of its name and the title first"
        } else {
            "in the legend, the mark at the left of its name, the order of the names and the title first"
        });
    }
    if t == "lineClusteredColumnComboChart" || (t == "clusteredColumnChart" && rules::continuous(v, model)) {
        let columns = v
            .fields
            .iter()
            .filter(|f| f.role.eq_ignore_ascii_case("Y"))
            .count();
        if columns > 1 || v.fields.iter().any(|f| f.role.eq_ignore_ascii_case("Series")) {
            out.push("the order of the columns in each category");
        }
    }
    if matches!(t, "tableEx" | "listSlicer") {
        out.push("the scroll bar");
    }
    if t == "tableEx" {
        let measure = |f: &FieldRef| matches!(f, FieldRef::Measure { .. } | FieldRef::Aggregation { .. });
        if v.fields.len() > 1 && v.fields.last().is_some_and(|f| measure(&f.field)) {
            out.push("the word Total, which goes as the first column holds a measure");
        }
    }
    let multiples = crate::visual_extras::SMALL_MULTIPLES_ROLE;
    if t != "pivotTable" && v.fields.iter().any(|f| f.role.eq_ignore_ascii_case(multiples)) {
        out.push("the order of the small multiples");
    }
    out
}

fn left(page: &Page, v: &Visual, model: Option<&SemanticModel>) -> Option<Left> {
    let t = v.visual_type.as_deref()?;
    let whole = whole(t);
    let mut stays = parts(v, model);
    if let Some((what, _)) = whole {
        stays.insert(0, what);
    }
    if stays.is_empty() {
        return None;
    }
    Some(Left {
        page: page.display_name.clone(),
        visual: v.name.clone(),
        kind: t.to_string(),
        title: crate::snapshot::visual_title(v),
        body: whole.is_some(),
        stays,
        instead: whole.and_then(|(_, i)| i),
    })
}

/// How many visuals of the session's report read from right to left, and what Desktop leaves of them.
pub(crate) fn of(s: &Session) -> (usize, Vec<Left>) {
    let Some(r) = s.report.as_ref() else {
        return (0, Vec::new());
    };
    let model = s.model.as_ref();
    let culture = model.and_then(|m| m.culture.as_deref());
    let mut count = 0usize;
    let mut out = Vec::new();
    for p in &r.pages {
        for v in &p.visuals {
            if v.visual_type.is_some() && crate::direction::visual_rtl(v, p, culture) {
                count = count.saturating_add(1);
                out.extend(left(p, v, model));
            }
        }
    }
    (count, out)
}

/// The list as a command's result gives it.
pub(crate) fn json(list: &[Left]) -> Value {
    let one = |l: &Left| {
        let mut o =
            json!({"page": l.page, "visual": l.visual, "type": l.kind, "whole": l.body, "stays": l.stays});
        if let Some(t) = &l.title {
            o["title"] = json!(t);
        }
        if let Some(i) = l.instead {
            o["instead"] = json!(i);
        }
        o
    };
    list.iter().take(MAX_LISTED).map(one).collect()
}

/// Whether a bookmark or a phone layout of `r` keeps places and sorts of its own.
fn own_places(r: &Report) -> bool {
    !r.bookmarks.is_empty() || r.resources.iter().any(|x| x.path.ends_with("mobile.json"))
}

/// What a save says of a report written turned: one line per visual Desktop leaves as it is, then one
/// for the small parts of the others.
pub(crate) fn warnings(s: &Session, count: usize, list: &[Left]) -> Vec<String> {
    let mut out = Vec::new();
    if count == 0 {
        return out;
    }
    let stay: Vec<&Left> = list.iter().filter(|l| l.body).collect();
    for l in stay.iter().take(MAX_NAMED) {
        let name = l.title.as_deref().unwrap_or(&l.visual);
        let instead = l.instead.map(|i| format!(". Instead: {i}")).unwrap_or_default();
        out.push(format!(
            "in Power BI Desktop, {} `{name}` on {} keeps from left to right: {}{instead}",
            l.kind,
            l.page,
            l.stays.join("; ")
        ));
    }
    if let Some(n) = stay.len().checked_sub(MAX_NAMED).filter(|n| *n > 0) {
        out.push(format!(
            "and {n} more visuals that Power BI Desktop leaves from left to right (`not_turned`)"
        ));
    }
    let mut small: Vec<(&str, usize)> = Vec::new();
    for what in list.iter().filter(|l| !l.body).flat_map(|l| &l.stays) {
        match small.iter_mut().find(|(w, _)| w == what) {
            Some((_, n)) => *n = n.saturating_add(1),
            None => small.push((what, 1)),
        }
    }
    if !small.is_empty() {
        let parts: Vec<String> = small.iter().map(|(w, n)| format!("{w} (visuals: {n})")).collect();
        out.push(format!(
            "in Power BI Desktop, some parts of the turned visuals stay from left to right: {}; `not_turned` \
             lists them by visual",
            parts.join("; ")
        ));
    }
    if s.report.as_ref().is_some_and(own_places) {
        out.push(
            "bookmarks and phone layouts are written as they are: what they keep of a visual (its sort, its \
             formatting, its place on a phone) is not turned for Power BI Desktop"
                .into(),
        );
    }
    out
}
