//! The settings of Power BI Desktop that turn a visual from right to left (G256 stage 2): one table
//! by visual type, each rule a formatting property, how its value is mirrored and what Desktop
//! shows when it is not set. What each does was observed in Desktop
//! (`docs/formats/reading-direction.md`); `crate::turn` writes them and takes them back.
//!
//! Role: map report layout (desktop-compatible)

use bicraft_model::NameCase;
use bicraft_model::{DataType, SemanticModel};
use bicraft_report::{FieldRef, Visual};
use serde_json::Value;

use crate::theme::Theme;

/// The two groups of formatting objects of a `visual`; a record names them by their place here.
pub(crate) const GROUPS: [&str; 2] = ["objects", "visualContainerObjects"];
const BODY: usize = 0;
const FRAME: usize = 1;

/// How a property's value is turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// `true` and `false`.
    Toggle,
    /// `'Left'` and `'Right'` (`'Auto'`: as left).
    Side,
    /// `'left'` and `'right'`.
    Align,
    /// The legend's ten places.
    Legend,
    /// A table's columns widened to its visual's right side, where nothing else is chosen.
    Grow,
    /// The Reading direction of BIcraft's own visuals, which turn themselves.
    Own,
}

/// When a rule applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum When {
    Always,
    /// The visual shows a legend.
    Legend,
    /// A continuous category axis; Desktop ignores the setting on one of texts.
    Continuous,
    /// Several columns side by side in each category of texts.
    SideBySide,
    /// Only a value that is set: what Desktop shows without one is not known.
    Set,
}

/// One setting.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Rule {
    pub group: usize,
    pub object: &'static str,
    pub property: &'static str,
    /// Desktop reads the object in its `default` state's entry (docs/formats/visual-options.md).
    pub state: bool,
    pub kind: Kind,
    /// What Desktop shows without the setting, a literal; the theme's value comes first.
    unset: &'static str,
    when: When,
}

const fn body(
    object: &'static str,
    property: &'static str,
    kind: Kind,
    unset: &'static str,
    when: When,
) -> Rule {
    Rule {
        group: BODY,
        object,
        property,
        state: false,
        kind,
        unset,
        when,
    }
}

const fn state(object: &'static str, property: &'static str, kind: Kind, unset: &'static str) -> Rule {
    Rule {
        state: true,
        ..body(object, property, kind, unset, When::Always)
    }
}

const fn frame(object: &'static str) -> Rule {
    Rule {
        group: FRAME,
        ..body(object, "alignment", Kind::Align, "'left'", When::Always)
    }
}

/// The title and the subtitle of every visual: an alignment alone, so an automatic one stays so.
const TITLES: [Rule; 2] = [frame("title"), frame("subTitle")];

const LEGEND: Rule = body("legend", "position", Kind::Legend, "'Top'", When::Legend);
const VALUES_SIDE: Rule = body(
    "valueAxis",
    "switchAxisPosition",
    Kind::Toggle,
    "false",
    When::Always,
);
const CATEGORIES_BACK: Rule = body(
    "categoryAxis",
    "invertAxis",
    Kind::Toggle,
    "false",
    When::Continuous,
);
/// The columns' alignment, one entry per field (`crate::turn` gives each its own).
pub(crate) const COLUMN: Rule = body(
    "columnFormatting",
    "alignment",
    Kind::Side,
    "'Left'",
    When::Always,
);

const BARS: &[Rule] = &[
    body("valueAxis", "invertAxis", Kind::Toggle, "false", When::Always),
    body(
        "categoryAxis",
        "switchAxisPosition",
        Kind::Toggle,
        "false",
        When::Always,
    ),
    LEGEND,
];
const COLUMNS: &[Rule] = &[VALUES_SIDE, CATEGORIES_BACK, LEGEND];
const CLUSTERED: &[Rule] = &[
    VALUES_SIDE,
    CATEGORIES_BACK,
    body(
        "layout",
        "seriesOrderReversed",
        Kind::Toggle,
        "false",
        When::SideBySide,
    ),
    LEGEND,
];
const SCATTER: &[Rule] = &[
    VALUES_SIDE,
    body("categoryAxis", "invertAxis", Kind::Toggle, "false", When::Always),
    LEGEND,
];
const TABLE: &[Rule] = &[
    // headers start from the left (docs/dev/render.md, "Tables and matrices")
    body("columnHeaders", "alignment", Kind::Side, "'Left'", When::Always),
    body("columnHeaders", "columnAdjustment", Kind::Grow, "", When::Always),
];
const CARD: &[Rule] = &[
    state("value", "horizontalAlignment", Kind::Align, "'left'"),
    state("label", "horizontalAlignment", Kind::Align, "'left'"),
];
const LIST_SLICER: &[Rule] = &[
    state("selectionIcon", "position", Kind::Side, "'Left'"),
    body("layout", "alignment", Kind::Align, "'left'", When::Always),
    state("value", "horizontalAlignment", Kind::Align, "'left'"),
];
const BUTTON_SLICER: &[Rule] = &[body(
    "value",
    "horizontalAlignment",
    Kind::Align,
    "'left'",
    When::Set,
)];
const OWN: &[Rule] = &[body("style", "direction", Kind::Own, "'ltr'", When::Always)];

/// The rules of the body of a visual of type `t`.
fn body_rules(t: &str) -> &'static [Rule] {
    match t {
        "barChart" | "clusteredBarChart" | "hundredPercentStackedBarChart" => BARS,
        "clusteredColumnChart" => CLUSTERED,
        "columnChart"
        | "hundredPercentStackedColumnChart"
        | "lineChart"
        | "areaChart"
        | "stackedAreaChart"
        | "hundredPercentStackedAreaChart"
        | "ribbonChart"
        | "lineStackedColumnComboChart"
        | "lineClusteredColumnComboChart" => COLUMNS,
        "scatterChart" => SCATTER,
        "pieChart" | "donutChart" | "treemap" => &[LEGEND],
        "waterfallChart" => &[VALUES_SIDE, LEGEND],
        "tableEx" => TABLE,
        "cardVisual" => CARD,
        "listSlicer" => LIST_SLICER,
        "advancedSlicerVisual" => BUTTON_SLICER,
        _ if own(t) => OWN,
        _ => &[],
    }
}

/// Whether `t` is one of BIcraft's own visuals, which turn themselves in Desktop too.
pub(crate) fn own(t: &str) -> bool {
    crate::builtin_visuals::find(t).is_some()
}

/// Visuals whose order from left to right is the one of their category's sort, when the
/// category is not on a continuous axis.
pub(crate) fn sorted(v: &Visual, model: Option<&SemanticModel>) -> bool {
    match v.visual_type.as_deref().unwrap_or("") {
        "pieChart" | "donutChart" => true,
        "clusteredColumnChart"
        | "columnChart"
        | "hundredPercentStackedColumnChart"
        | "lineChart"
        | "areaChart"
        | "stackedAreaChart"
        | "hundredPercentStackedAreaChart"
        | "ribbonChart"
        | "lineStackedColumnComboChart"
        | "lineClusteredColumnComboChart" => !continuous(v, model),
        _ => false,
    }
}

/// The role whose fields a visual of type `t` lays out from left to right in their own order.
pub(crate) fn field_role(t: &str) -> Option<&'static str> {
    match t {
        "tableEx" => Some("Values"),
        "cardVisual" => Some("Data"),
        _ => None,
    }
}

/// Drawn alike in both directions but for a title of the author's.
fn no_title_of_its_own(t: &str) -> bool {
    matches!(t, "textbox" | "pageNavigator" | "bookmarkNavigator") || crate::direction::same_both_ways(t)
}

/// The rules that apply to `v`, its frame's included.
pub(crate) fn rules<'a>(v: &'a Visual, model: Option<&'a SemanticModel>) -> impl Iterator<Item = Rule> + 'a {
    let t = v.visual_type.as_deref().unwrap_or("");
    let titled = |r: &Rule| {
        !no_title_of_its_own(t)
            || v.visual_extra
                .get(GROUPS[FRAME])
                .and_then(|o| o.get(r.object))
                .is_some()
    };
    let frame = TITLES.iter().filter(move |r| titled(r));
    let body = body_rules(t).iter().filter(move |r| match r.when {
        When::Always | When::Set => true,
        When::Legend => legend(v),
        When::Continuous => continuous(v, model),
        When::SideBySide => series(v) && !continuous(v, model),
    });
    frame.chain(body).copied()
}

/// Every rule of `v`'s type, whether it applies to `v` now or not.
pub(crate) fn of_type(v: &Visual) -> impl Iterator<Item = Rule> + use<> {
    let t = v.visual_type.as_deref().unwrap_or("");
    let column = (t == "tableEx").then_some(&COLUMN);
    TITLES.iter().chain(body_rules(t)).chain(column).copied()
}

/// The rule a record's setting is of; `None` for one no version of BIcraft writes.
pub(crate) fn named(group: usize, object: &str, property: &str) -> Option<Kind> {
    let is = |r: &&Rule| r.group == group && r.object == object && r.property == property;
    TITLES
        .iter()
        .chain([&COLUMN])
        .chain([BARS, CLUSTERED, TABLE, CARD, LIST_SLICER, OWN].concat().iter())
        .find(is)
        .map(|r| r.kind)
}

/// What Desktop shows on `v` without this setting (`Some(None)`: it depends on the field); `None`
/// when `v`'s type has not the setting: a type changed in Desktop leaves settings behind.
pub(crate) fn unset(v: &Visual, group: usize, object: &str, property: &str) -> Option<Option<&'static str>> {
    let t = v.visual_type.as_deref().unwrap_or("");
    let is = |r: &&Rule| r.group == group && r.object == object && r.property == property;
    if t == "tableEx" && is(&&COLUMN) {
        return Some(None);
    }
    let r = TITLES.iter().chain(body_rules(t)).find(is)?;
    Some(Some(r.unset))
}

/// `value`, a literal, on the other side; `None` for one that stays (a centre) or that the rule does
/// not know. Twice gives the value back, but for `'Auto'`.
pub(crate) fn mirror(kind: Kind, value: &str) -> Option<&'static str> {
    const PAIRS: [(&str, &str); 4] = [
        ("'Top'", "'TopRight'"),
        ("'Bottom'", "'BottomRight'"),
        ("'Left'", "'Right'"),
        ("'LeftCenter'", "'RightCenter'"),
    ];
    match (kind, value) {
        (Kind::Toggle, "true") => Some("false"),
        (Kind::Toggle, "false") => Some("true"),
        (Kind::Side, "'Left'" | "'Auto'") => Some("'Right'"),
        (Kind::Side, "'Right'") => Some("'Left'"),
        (Kind::Align, "'left'") => Some("'right'"),
        (Kind::Align, "'right'") => Some("'left'"),
        (Kind::Legend, v) => PAIRS.iter().find_map(|(a, b)| match v {
            _ if v == *a => Some(*b),
            _ if v == *b => Some(*a),
            _ => None,
        }),
        _ => None,
    }
}

impl Rule {
    /// Whether `v` gives the setting by a measure or a rule, which nothing turns.
    pub(crate) fn follows(&self, v: &Visual) -> bool {
        let group = GROUPS.get(self.group).and_then(|g| v.visual_extra.get(*g));
        let entries = group.and_then(|g| g.get(self.object)).and_then(Value::as_array);
        entries
            .into_iter()
            .flatten()
            .filter_map(|e| e.get("properties")?.get(self.property)?.get("expr"))
            .any(|e| e.get("Literal").is_none())
    }

    /// The value to write where `v` sets none; `None` when nothing is to be written.
    pub(crate) fn written(&self, v: &Visual, theme: Option<&Theme>) -> Option<&'static str> {
        let from_theme = crate::theme::visual_sources(v, theme, self.object)
            .into_iter()
            .rev()
            .filter(|(_, theme)| *theme)
            .find_map(|(e, _)| crate::theme::entry_value(e, self.property, true, None))
            .and_then(|x| match x {
                Value::Bool(b) => Some(b.to_string()),
                Value::String(s) => Some(format!("'{s}'")),
                _ => None,
            });
        match self.kind {
            Kind::Grow => {
                // widths the author gave stay
                let widths = v
                    .visual_extra
                    .get(GROUPS[BODY])
                    .and_then(|o| o.get("columnWidth"));
                return (from_theme.is_none() && widths.is_none()).then_some("'growToFit'");
            }
            Kind::Own => return Some("'rtl'"),
            _ if self.when == When::Set => return None,
            _ => {}
        }
        // a treemap's legend is under its tiles in Desktop's newer look
        let under = self.kind == Kind::Legend && v.visual_type.as_deref() == Some("treemap");
        let unset = match (&from_theme, under) {
            (Some(x), _) => x.as_str(),
            (None, true) if theme.is_some_and(|t| t.fluent2) => "'Bottom'",
            _ => self.unset,
        };
        mirror(self.kind, unset).filter(|w| *w != unset)
    }
}

/// The alignment that turns a column of field `f` with none of its own: Desktop puts texts at the
/// left and numbers at the right.
pub(crate) fn column_written(f: &FieldRef, model: Option<&SemanticModel>) -> &'static str {
    if number(f, model) { "'Left'" } else { "'Right'" }
}

fn is_number(t: DataType) -> bool {
    matches!(t, DataType::Int64 | DataType::Double | DataType::Decimal)
}

fn column_type(model: Option<&SemanticModel>, table: &str, column: &str) -> Option<DataType> {
    let t = model?.table(table)?;
    t.columns
        .iter()
        .find(|c| c.name.same_name(column))
        .map(|c| c.data_type)
}

/// Whether measure `m` of `table` gives texts: as the model declares, else as its DAX says.
fn measure_is_text(model: &SemanticModel, table: &str, m: &bicraft_model::Measure) -> bool {
    use bicraft_dax::types::{ScalarType, ValueType};
    if let Some(t) = m.extra.get("dataType").and_then(Value::as_str) {
        return t.eq_ignore_ascii_case("string");
    }
    let context = bicraft_dax::Context {
        model: Some(model),
        table: Some(table),
    };
    let checked = bicraft_dax::validate_as(&m.expression, &context, bicraft_dax::ExprKind::Measure);
    checked.result_type == Some(ValueType::Scalar(ScalarType::String))
}

/// Whether `f` gives numbers. A measure does unless it gives texts.
fn number(f: &FieldRef, model: Option<&SemanticModel>) -> bool {
    match f {
        FieldRef::Column { table, column } => column_type(model, table, column).is_some_and(is_number),
        FieldRef::Aggregation {
            table,
            column,
            function,
        } => {
            !matches!(function.to_ascii_lowercase().as_str(), "min" | "max")
                || column_type(model, table, column).is_none_or(is_number)
        }
        FieldRef::Measure { table, measure } => !model
            .and_then(|m| {
                let t = m.table(table)?;
                let found = t.measures.iter().find(|m| m.name.same_name(measure))?;
                Some(measure_is_text(m, t.name.as_str(), found))
            })
            .unwrap_or(false),
        FieldRef::Other { .. } => false,
    }
}

fn bound(v: &Visual, role: &str) -> usize {
    v.fields
        .iter()
        .filter(|f| f.role.eq_ignore_ascii_case(role))
        .count()
}

/// Whether `v` draws several series.
pub(crate) fn series(v: &Visual) -> bool {
    bound(v, "Series") > 0 || bound(v, "Y").saturating_add(bound(v, "Y2")) > 1
}

/// Whether `v` can show a legend.
pub(crate) fn legend(v: &Visual) -> bool {
    match v.visual_type.as_deref().unwrap_or("") {
        "pieChart" | "donutChart" | "treemap" | "waterfallChart" => !v.fields.is_empty(),
        "scatterChart" => bound(v, "Series") > 0,
        t => body_rules(t).iter().any(|r| r.kind == Kind::Legend) && series(v),
    }
}

/// Whether `v`'s category axis is continuous: one field of numbers or dates, unless the axis is set
/// categorical.
pub(crate) fn continuous(v: &Visual, model: Option<&SemanticModel>) -> bool {
    let set = v
        .visual_extra
        .get(GROUPS[BODY])
        .and_then(|o| o.get("categoryAxis"))
        .and_then(|o| o.get(0))
        .and_then(|e| e.get("properties"))
        .and_then(|p| p.get("axisType"))
        .and_then(literal);
    let mut shown = shown_categories(v).into_iter();
    let (Some(f), None) = (shown.next(), shown.next()) else {
        return false;
    };
    let kind = match &f {
        FieldRef::Column { table, column } => column_type(model, table, column),
        _ => return false,
    };
    set != Some("'Categorical'")
        && match kind {
            Some(t) => is_number(t) || t == DataType::DateTime,
            // a model that cannot be read: the axis says it
            None => set == Some("'Scalar'"),
        }
}

/// The category fields `v` shows: those of its drill level.
fn shown_categories(v: &Visual) -> Vec<FieldRef> {
    let out = crate::preview::drilled_out(v);
    v.fields
        .iter()
        .enumerate()
        .filter(|(i, f)| f.role.eq_ignore_ascii_case("Category") && out.get(*i) != Some(&true))
        .map(|(_, f)| f.field.clone())
        .collect()
}

/// The text of a formatting property's literal.
pub(crate) fn literal(p: &Value) -> Option<&str> {
    p.get("expr")?.get("Literal")?.get("Value")?.as_str()
}
