//! The Report view's Filters pane, as in Power BI Desktop (docs/dev/interface.md, "Filter cards"): three sections,
//! **Filters on this visual** (the selected visual's cards, plus one card per bound field that
//! has none yet), **Filters on this page** and **Filters on all pages**. Each card shows its
//! field and its condition ("is Wheels", "is greater than 10", "Top 3 by Total"); expanded, it
//! edits the condition:
//!
//! - **Basic filtering**: a search box and the column's values (from the engine,
//!   `column.values`) as checkboxes, with Select all; each click applies at once, unless the
//!   report's query reduction (`report.query_reduction` `filters`) asks for Apply buttons: then
//!   the clicks wait in the pane (pure view state, marked "Not applied" in words) until the
//!   card's Apply filter (`apply_buttons`) or the pane's single Apply all (`single_button`) runs
//!   the waiting edits; with the single Apply all, the Apply filter of an advanced, Top N or
//!   relative card waits there too;
//! - **Advanced filtering**: one or two conditions (is, is not, is less than…, contains, starts
//!   with, is blank…) joined by And / Or, applied with Apply filter;
//! - **Top N** (visual filters only, as in Desktop): Top or Bottom, the count and the field it
//!   ranks by (typed, or dragged from the Data pane), applied with Apply filter (Desktop has
//!   no Top N on page or report filters);
//! - **Relative date filtering** and **Relative time filtering** (date columns): is in the last
//!   / this / next, the count, the period (days to calendar years; minutes, hours) and Include
//!   today, applied with Apply filter (`relative`).
//!
//! Each card's header has Desktop's lock and eye: locked, a reader cannot change the card;
//! hidden, a reader does not see it (`*.filter {field, locked | hidden}`, the condition kept). A
//! reader's pane leaves hidden cards out and shows the lock of locked ones.
//!
//! The eraser clears a card's condition and keeps the card; × removes a card added by hand. A
//! field dragged from the Data pane onto a section adds an empty card there. Every edit is an
//! engine command (`visual.filter`, `page.filter`, `report.filter`, the `*.clear_filters`), so
//! the page re-renders with the filters applied from the next snapshot; a reader, or a command
//! the session cannot run, leaves the pane read-only with the reason as tooltip.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use bicraft_locale::collation::TextIdentity;
use egui::{Align2, CornerRadius, DragAndDrop, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::panes::{Drag, Field, column_text, measure_text, reason};
use crate::ribbon;
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// The commands the pane runs (the coverage test reads it).
pub const COMMANDS: &[&str] = &[
    "visual.filter",
    "visual.clear_filters",
    "page.filter",
    "page.clear_filters",
    "report.filter",
    "report.clear_filters",
    "column.values",
    "report.settings",
    "filter.order",
    MOVE,
];

/// Whether the report shows the Filters pane to readers (`report.settings.filter_pane_visible`
/// in the snapshot; a report without the setting shows it).
pub fn visible_to_readers(app: &App) -> bool {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/settings/filter_pane_visible"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Whether the page shown has a filter its reader sees without selecting a visual: a card of the
/// page or of the report that is not hidden.
pub fn page_has_filters(app: &App) -> bool {
    let Some(snap) = app.loaded.as_ref().map(|l| &l.snap) else {
        return false;
    };
    [
        snap.pointer(&format!("/report/pages/{}/filters", app.active_page())),
        snap.pointer("/report/filters"),
    ]
    .into_iter()
    .any(|cards| cards_of(cards).iter().any(|c| !c.hidden))
}

/// Whether the Filters pane has its search box: the report's "Enable search for the Filters
/// pane" (`report.settings.filter_pane_search` in the snapshot, `disableFilterPaneSearch`; on
/// when absent). Off, the pane has no search box, for the author and the readers alike.
pub fn search_enabled(app: &App) -> bool {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/settings/filter_pane_search"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// Whether the window is a reader's and the report hides the Filters pane from readers: then the
/// pane and its rail icon are not shown.
pub fn hidden_from_reader(app: &App) -> bool {
    app.reads_only() && !visible_to_readers(app)
}

/// Most values a basic card draws.
const MAX_SHOWN: usize = 500;
/// Most cards drawn per section.
const MAX_CARDS: usize = 100;
/// Longest label drawn (characters).
const MAX_LABEL: usize = 48;

/// Which section a card is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Scope {
    Visual,
    Page,
    Report,
}

impl Scope {
    fn prefix(self) -> &'static str {
        match self {
            Scope::Visual => "visual",
            Scope::Page => "page",
            Scope::Report => "report",
        }
    }

    fn filter_cmd(self) -> &'static str {
        match self {
            Scope::Visual => "visual.filter",
            Scope::Page => "page.filter",
            Scope::Report => "report.filter",
        }
    }

    fn clear_cmd(self) -> &'static str {
        match self {
            Scope::Visual => "visual.clear_filters",
            Scope::Page => "page.clear_filters",
            Scope::Report => "report.clear_filters",
        }
    }

    pub fn title(self, l: Lang) -> &'static str {
        match self {
            Scope::Visual => l.t("Filters on this visual", "Filtres sur ce visuel"),
            Scope::Page => l.t("Filters on this page", "Filtres sur cette page"),
            Scope::Report => l.t("Filters on all pages", "Filtres sur toutes les pages"),
        }
    }
}

/// The filter type a card edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    #[default]
    Basic,
    Advanced,
    TopN,
    /// Relative date filtering (date columns).
    RelativeDate,
    /// Relative time filtering (date columns).
    RelativeTime,
}

/// What an advanced or top N card is being edited to (applied with Apply filter).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Draft {
    pub mode: Mode,
    pub op1: String,
    pub value1: String,
    pub op2: String,
    pub value2: String,
    pub or: bool,
    pub bottom: bool,
    pub count: String,
    pub by: String,
    /// Relative filters: `last`, `next` or `this`.
    pub rel_range: String,
    /// Relative filters: how many periods.
    pub rel_count: String,
    /// Relative filters: the period (`days`, `calendar_months`, `hours`…).
    pub rel_unit: String,
    /// Relative date filters: today included.
    pub rel_today: bool,
}

/// The pane's view state (pure UI: never sent anywhere).
#[derive(Debug, Default)]
pub struct FiltersUi {
    /// The pane's search text: filters the cards by field, as Desktop's Visualizations-pane
    /// search does.
    pub find: String,
    /// Cards expanded (their keys).
    pub open: BTreeSet<String>,
    /// Each basic card's search text.
    pub search: BTreeMap<String, String>,
    /// Each card's edit in progress.
    pub drafts: BTreeMap<String, Draft>,
    /// Values of columns (by field text): the snapshot revision they were read at, the values,
    /// whether the list was cut.
    pub values: BTreeMap<String, (u64, Vec<Value>, bool)>,
    /// Columns whose values were asked for (field text, revision).
    pub asked: BTreeSet<(String, u64)>,
    /// Filter edits waiting for an Apply button (query reduction), by card key.
    pub queued: BTreeMap<String, Queued>,
}

/// A basic card's edit held until applied (query reduction's Apply buttons): the command it
/// runs and the card as it will read.
#[derive(Debug, Clone, PartialEq)]
pub struct Queued {
    pub id: &'static str,
    pub params: Value,
    /// The card's type and condition once applied (`none` and null for a cleared card).
    pub ty: String,
    pub condition: Value,
}

/// When a basic filter's change applies (query reduction's `filters` option).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Defer {
    /// At once (Desktop's default).
    Instantly,
    /// With an Apply filter button on each card.
    PerCard,
    /// With one Apply all button for the whole pane.
    Single,
}

/// The report's query reduction option for basic filters (the snapshot's
/// `report.settings.query_reduction.filters`).
pub fn defer_of(snap: &Value) -> Defer {
    match snap
        .pointer("/report/settings/query_reduction/filters")
        .and_then(Value::as_str)
    {
        Some("apply_buttons") => Defer::PerCard,
        Some("single_button") => Defer::Single,
        _ => Defer::Instantly,
    }
}

/// One filter card, from the snapshot (`filters[]`) or a bound field without one.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    /// The field as commands write it (`Sales[Category]`, `[Total]`, `Sum(Sales[Amount])`).
    pub field: String,
    /// `column`, `measure`, `aggregation`, `other`.
    pub kind: String,
    pub table: Option<String>,
    /// The column's or measure's name.
    pub name: Option<String>,
    /// `basic`, `advanced`, `topn`, `none`, `other`.
    pub ty: String,
    pub condition: Value,
    /// Made by Desktop for a bound field (`howCreated: Auto`), or a bound field with no card:
    /// it cannot be removed, only cleared.
    pub auto: bool,
    /// Hidden from readers (`isHiddenInViewMode`, the eye).
    pub hidden: bool,
    /// Readers cannot change it (`isLockedInViewMode`, the lock).
    pub locked: bool,
    /// A date column (relative date and time filtering offered), from the snapshot's model.
    pub date: bool,
    /// The card is in the level's `filterConfig` (a bound field without a card is not): it can
    /// be dragged to a new place.
    pub own: bool,
    /// It takes one value at a time ("Require single selection").
    pub single: bool,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

fn arr(v: Option<&Value>) -> &[Value] {
    v.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

/// The cards of a snapshot `filters` list.
pub fn cards_of(list: Option<&Value>) -> Vec<Card> {
    arr(list)
        .iter()
        .take(MAX_CARDS)
        .filter_map(|c| {
            let kind = s(c, "kind").unwrap_or_else(|| "other".into());
            // an Include or Exclude card has no field: it goes by its name
            let field = if kind == "points" {
                s(c, "name")?
            } else {
                s(c, "field")?
            };
            let name = if kind == "measure" {
                s(c, "measure")
            } else {
                s(c, "column")
            };
            Some(Card {
                field,
                kind,
                table: s(c, "table"),
                name,
                ty: s(c, "type").unwrap_or_else(|| "none".into()),
                condition: c.get("condition").cloned().unwrap_or(Value::Null),
                auto: s(c, "how_created").as_deref() == Some("Auto"),
                hidden: c.get("hidden").and_then(Value::as_bool).unwrap_or(false),
                locked: c.get("locked").and_then(Value::as_bool).unwrap_or(false),
                date: false,
                own: true,
                single: c.get("single_select").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

/// A visual's cards: its own, then one per bound field without a card (Desktop lists every
/// field of the visual there).
pub fn visual_cards(v: &Value) -> Vec<Card> {
    let mut out = cards_of(v.get("filters"));
    for f in arr(v.get("fields")).iter().take(MAX_CARDS) {
        let (Some(text), Some(kind)) = (s(f, "text"), s(f, "kind")) else {
            continue;
        };
        if !matches!(kind.as_str(), "column" | "measure" | "aggregation") {
            continue;
        }
        if out.iter().any(|c| c.field.eq_ignore_ascii_case(&text)) {
            continue;
        }
        out.push(Card {
            field: text,
            kind,
            table: s(f, "table"),
            name: s(f, "name"),
            ty: "none".into(),
            condition: Value::Null,
            auto: true,
            hidden: false,
            locked: false,
            date: false,
            own: false,
            single: false,
        });
    }
    // the pane's order: the engine's for the visual's own cards, the bound fields without a card
    // sorted in by name unless the order is custom (they then come last)
    match v.get("filter_sort").and_then(Value::as_str) {
        Some("custom") => {}
        Some("descending") => out.sort_by_key(|c| std::cmp::Reverse(sort_name(c))),
        _ => out.sort_by_key(sort_name),
    }
    out
}

/// The name a card is sorted by (its column's or measure's, as the engine sorts).
fn sort_name(c: &Card) -> String {
    // Include and Exclude are sorted by their title, as Desktop sorts them
    match (c.kind.as_str(), c.ty.as_str()) {
        ("points", "exclude") => "excluded".into(),
        ("points", _) => "included".into(),
        _ => c.name.as_deref().unwrap_or(&c.field).to_lowercase(),
    }
}

/// Moves a card to another section of the pane.
const MOVE: &str = "filter.move";

/// A filter card dragged to a new place in its section (`filter.order`), or to another section
/// ([`MOVE`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CardDrag {
    pub scope: Scope,
    pub field: String,
    /// [`MOVE`]'s parameters, without where it goes.
    from: Value,
    /// It may filter a page or the report.
    everywhere: bool,
}

/// Marks the cards on date columns of the snapshot's model (relative filtering is offered there).
pub fn mark_dates(cards: &mut [Card], snap: &Value) {
    let tables = arr(snap.pointer("/model/tables"));
    for c in cards.iter_mut().filter(|c| c.kind == "column") {
        let (Some(t), Some(n)) = (&c.table, &c.name) else {
            continue;
        };
        c.date = tables
            .iter()
            .filter(|x| s(x, "name").is_some_and(|x| x.eq_ignore_ascii_case(t)))
            .flat_map(|x| arr(x.get("columns")))
            .any(|col| {
                s(col, "name").is_some_and(|x| x.eq_ignore_ascii_case(n))
                    && s(col, "data_type").is_some_and(|d| d.eq_ignore_ascii_case("dateTime"))
            });
    }
}

/// The relative ranges, as `relative.range` names them.
pub const REL_RANGES: [&str; 3] = ["last", "this", "next"];

/// The words of a relative range around its number and its period: the range's own (the list
/// shows them), those between the two, those after the period.
fn range_words(range: &str, l: Lang) -> [&'static str; 3] {
    let ([range, between], after) = match range {
        "this" => {
            let ([this], after) = crate::i18n::around!(
                l,
                "is in this {unit}",
                "est dans la période en cours {unit}",
                unit
            );
            ([this, ""], after)
        }
        "next" => crate::i18n::around!(
            l,
            "is in the next {n} {unit}",
            "est dans les prochains {n} {unit}",
            n,
            unit
        ),
        _ => crate::i18n::around!(
            l,
            "is in the last {n} {unit}",
            "est dans les derniers {n} {unit}",
            n,
            unit
        ),
    };
    [range, between, after]
}

/// The relative date periods, as `relative.unit` names them, with their words (EN, FR).
pub const REL_DATE_UNITS: &[(&str, &str, &str)] = &[
    ("days", "Days", "Jours"),
    ("weeks", "Weeks", "Semaines"),
    ("calendar_weeks", "Weeks (calendar)", "Semaines (calendaires)"),
    ("months", "Months", "Mois"),
    ("calendar_months", "Months (calendar)", "Mois (calendaires)"),
    ("years", "Years", "Années"),
    ("calendar_years", "Years (calendar)", "Années (calendaires)"),
];

/// The relative time periods.
pub const REL_TIME_UNITS: &[(&str, &str, &str)] =
    &[("minutes", "Minutes", "Minutes"), ("hours", "Hours", "Heures")];

/// A relative condition in words: `is in the last 3 days`, `is in this month`, `est dans les 2
/// dernières semaines calendaires`.
pub fn relative_words(rel: &Value, l: Lang) -> String {
    let range = rel.get("range").and_then(Value::as_str).unwrap_or("last");
    let n = rel.get("count").and_then(Value::as_u64).unwrap_or(1);
    let unit = rel.get("unit").and_then(Value::as_str).unwrap_or("days");
    let today = rel.get("include_today").and_then(Value::as_bool).unwrap_or(true);
    let calendar = unit.starts_with("calendar_");
    let base = unit.trim_start_matches("calendar_");
    // whole phrases: the words around the unit agree with it in many languages
    let next = range == "next";
    let mut t = if range == "this" {
        match base {
            "minutes" => l.t("is in this minute", "est dans cette minute"),
            "hours" => l.t("is in this hour", "est dans cette heure"),
            "weeks" => l.t("is in this week", "est dans cette semaine"),
            "months" => l.t("is in this month", "est dans ce mois"),
            "years" => l.t("is in this year", "est dans cette année"),
            _ => l.t("is in this day", "est dans ce jour"),
        }
        .to_string()
    } else {
        match (base, calendar, next) {
            ("minutes", _, true) => crate::trn!(
                l,
                n,
                ["is in the next {n} minute", "is in the next {n} minutes"],
                [
                    "est dans la prochaine minute",
                    "est dans les {n} prochaines minutes"
                ]
            ),
            ("minutes", _, false) => crate::trn!(
                l,
                n,
                ["is in the last {n} minute", "is in the last {n} minutes"],
                [
                    "est dans la dernière minute",
                    "est dans les {n} dernières minutes"
                ]
            ),
            ("hours", _, true) => crate::trn!(
                l,
                n,
                ["is in the next {n} hour", "is in the next {n} hours"],
                [
                    "est dans la prochaine heure",
                    "est dans les {n} prochaines heures"
                ]
            ),
            ("hours", _, false) => crate::trn!(
                l,
                n,
                ["is in the last {n} hour", "is in the last {n} hours"],
                ["est dans la dernière heure", "est dans les {n} dernières heures"]
            ),
            ("weeks", true, true) => crate::trn!(
                l,
                n,
                [
                    "is in the next {n} calendar week",
                    "is in the next {n} calendar weeks"
                ],
                [
                    "est dans la prochaine semaine calendaire",
                    "est dans les {n} prochaines semaines calendaires"
                ]
            ),
            ("weeks", true, false) => crate::trn!(
                l,
                n,
                [
                    "is in the last {n} calendar week",
                    "is in the last {n} calendar weeks"
                ],
                [
                    "est dans la dernière semaine calendaire",
                    "est dans les {n} dernières semaines calendaires"
                ]
            ),
            ("weeks", false, true) => crate::trn!(
                l,
                n,
                ["is in the next {n} week", "is in the next {n} weeks"],
                [
                    "est dans la prochaine semaine",
                    "est dans les {n} prochaines semaines"
                ]
            ),
            ("weeks", false, false) => crate::trn!(
                l,
                n,
                ["is in the last {n} week", "is in the last {n} weeks"],
                [
                    "est dans la dernière semaine",
                    "est dans les {n} dernières semaines"
                ]
            ),
            ("months", true, true) => crate::trn!(
                l,
                n,
                [
                    "is in the next {n} calendar month",
                    "is in the next {n} calendar months"
                ],
                [
                    "est dans le prochain mois calendaire",
                    "est dans les {n} prochains mois calendaires"
                ]
            ),
            ("months", true, false) => crate::trn!(
                l,
                n,
                [
                    "is in the last {n} calendar month",
                    "is in the last {n} calendar months"
                ],
                [
                    "est dans le dernier mois calendaire",
                    "est dans les {n} derniers mois calendaires"
                ]
            ),
            ("months", false, true) => crate::trn!(
                l,
                n,
                ["is in the next {n} month", "is in the next {n} months"],
                ["est dans le prochain mois", "est dans les {n} prochains mois"]
            ),
            ("months", false, false) => crate::trn!(
                l,
                n,
                ["is in the last {n} month", "is in the last {n} months"],
                ["est dans le dernier mois", "est dans les {n} derniers mois"]
            ),
            ("years", true, true) => crate::trn!(
                l,
                n,
                [
                    "is in the next {n} calendar year",
                    "is in the next {n} calendar years"
                ],
                [
                    "est dans la prochaine année calendaire",
                    "est dans les {n} prochaines années calendaires"
                ]
            ),
            ("years", true, false) => crate::trn!(
                l,
                n,
                [
                    "is in the last {n} calendar year",
                    "is in the last {n} calendar years"
                ],
                [
                    "est dans la dernière année calendaire",
                    "est dans les {n} dernières années calendaires"
                ]
            ),
            ("years", false, true) => crate::trn!(
                l,
                n,
                ["is in the next {n} year", "is in the next {n} years"],
                [
                    "est dans la prochaine année",
                    "est dans les {n} prochaines années"
                ]
            ),
            ("years", false, false) => crate::trn!(
                l,
                n,
                ["is in the last {n} year", "is in the last {n} years"],
                ["est dans la dernière année", "est dans les {n} dernières années"]
            ),
            (_, _, true) => crate::trn!(
                l,
                n,
                ["is in the next {n} day", "is in the next {n} days"],
                ["est dans le prochain jour", "est dans les {n} prochains jours"]
            ),
            (_, _, false) => crate::trn!(
                l,
                n,
                ["is in the last {n} day", "is in the last {n} days"],
                ["est dans le dernier jour", "est dans les {n} derniers jours"]
            ),
        }
    };
    if !today && range != "this" && !matches!(base, "minutes" | "hours") {
        t = crate::tr!(
            l,
            "{range} (not including today)",
            "{range} (sans aujourd'hui)",
            range = t
        );
    }
    t
}

/// A card's title: the field's name (an aggregation as Desktop names it); an Include or Exclude
/// card's type and number of points, `Excluded (2)`.
pub fn card_label(c: &Card, l: Lang) -> String {
    if c.kind == "points" {
        let n = arr(c.condition.get("points")).len();
        let what = if c.ty == "exclude" {
            l.t("Excluded", "Exclus")
        } else {
            l.t("Included", "Inclus")
        };
        return format!("{what} ({n})");
    }
    let name = c.name.clone().unwrap_or_else(|| c.field.clone());
    if c.kind == "aggregation"
        && let Some(f) = c.field.split('(').next().filter(|f| !f.is_empty())
    {
        return match f.to_ascii_lowercase().as_str() {
            "sum" => crate::tr!(l, "Sum of {name}", "Somme de {name}", name),
            "avg" => crate::tr!(l, "Average of {name}", "Moyenne de {name}", name),
            "min" => crate::tr!(l, "Min of {name}", "Min de {name}", name),
            "max" => crate::tr!(l, "Max of {name}", "Max de {name}", name),
            "count" => crate::tr!(l, "Count of {name}", "Nombre de {name}", name),
            _ => format!("{f} {name}"),
        };
    }
    name
}

/// The points of an Include or Exclude card as the pane writes them, in the card's order: each
/// value followed by its column's name, the values of one point joined by `+`
/// (`Toys (Category) + Gamma (Product)`), at most `limit`.
pub fn point_texts(c: &Card, l: Lang, limit: usize) -> Vec<String> {
    arr(c.condition.get("points"))
        .iter()
        .take(limit)
        .map(|p| {
            arr(Some(p))
                .iter()
                .map(|e| {
                    let field = e.get("field").and_then(Value::as_str).unwrap_or_default();
                    // 'Table'[Column] -> Column
                    let column = field
                        .rsplit_once('[')
                        .map_or(field, |(_, c)| c.strip_suffix(']').unwrap_or(c));
                    format!(
                        "{} ({column})",
                        value_text(e.get("value").unwrap_or(&Value::Null), l)
                    )
                })
                .collect::<Vec<_>>()
                .join(" + ")
        })
        .collect()
}

/// A value as a card writes it (`(Blank)` for null).
pub fn value_text(v: &Value, l: Lang) -> String {
    match v {
        Value::Null => l.t("(Blank)", "(Vide)").to_string(),
        Value::String(s) => s.strip_suffix("T00:00:00").unwrap_or(s).to_string(),
        other => other.to_string(),
    }
}

/// The advanced operators, as `visual.filter` names them, with Desktop's words (EN, FR) and
/// whether they need a value.
pub const OPS: &[(&str, &str, &str, bool)] = &[
    ("<", "is less than", "est inférieur à", true),
    ("<=", "is less than or equal to", "est inférieur ou égal à", true),
    (">", "is greater than", "est supérieur à", true),
    (
        ">=",
        "is greater than or equal to",
        "est supérieur ou égal à",
        true,
    ),
    ("=", "is", "est", true),
    ("<>", "is not", "n'est pas", true),
    ("contains", "contains", "contient", true),
    ("not_contains", "does not contain", "ne contient pas", true),
    ("starts_with", "starts with", "commence par", true),
    (
        "not_starts_with",
        "does not start with",
        "ne commence pas par",
        true,
    ),
    ("blank", "is blank", "est vide", false),
    ("not_blank", "is not blank", "n'est pas vide", false),
];

fn op_words(op: &str, l: Lang) -> String {
    OPS.iter()
        .find(|o| o.0.eq_ignore_ascii_case(op))
        .map_or_else(|| op.to_string(), |o| l.t(o.1, o.2).to_string())
}

/// One advanced condition in Desktop's words (`is greater than 10`, `is blank`).
fn condition_words(op: &str, value: &Value, l: Lang) -> String {
    match (op, value) {
        ("=", Value::Null) => op_words("blank", l),
        ("<>", Value::Null) => op_words("not_blank", l),
        _ => {
            let value = value_text(value, l);
            match op.to_ascii_lowercase().as_str() {
                "<" => crate::tr!(l, "is less than {value}", "est inférieur à {value}", value),
                "<=" => crate::tr!(
                    l,
                    "is less than or equal to {value}",
                    "est inférieur ou égal à {value}",
                    value
                ),
                ">" => crate::tr!(l, "is greater than {value}", "est supérieur à {value}", value),
                ">=" => crate::tr!(
                    l,
                    "is greater than or equal to {value}",
                    "est supérieur ou égal à {value}",
                    value
                ),
                "=" => crate::tr!(l, "is {list}", "est {list}", list = value),
                "<>" => crate::tr!(l, "is not {list}", "n'est pas {list}", list = value),
                "contains" => crate::tr!(l, "contains {value}", "contient {value}", value),
                "not_contains" => {
                    crate::tr!(l, "does not contain {value}", "ne contient pas {value}", value)
                }
                "starts_with" => crate::tr!(l, "starts with {value}", "commence par {value}", value),
                "not_starts_with" => crate::tr!(
                    l,
                    "does not start with {value}",
                    "ne commence pas par {value}",
                    value
                ),
                // `blank` and `not_blank` take no value; an operator BIcraft does not know
                _ => format!("{} {value}", op_words(op, l)),
            }
        }
    }
}

/// A card's condition in plain words: `is (All)`, `is Wheels, Toys`, `is not Toys`,
/// `is greater than 10 and is less than 20`, `Top 3 by Total`.
pub fn summary(c: &Card, l: Lang) -> String {
    let all = || l.t("is (All)", "est (Tout)").to_string();
    let list = |key: &str| -> Vec<String> {
        let all = arr(c.condition.get(key));
        let more = (all.len() > 6).then(|| "…".to_string());
        all.iter().take(6).map(|v| value_text(v, l)).chain(more).collect()
    };
    match c.ty.as_str() {
        "include" | "exclude" if c.kind == "points" => {
            let mut t = point_texts(c, l, 20).join(", ");
            if arr(c.condition.get("points")).len() > 20 {
                t.push_str(", …");
            }
            t
        }
        "basic" if c.condition.get("not_in").is_some() => {
            crate::tr!(
                l,
                "is not {list}",
                "n'est pas {list}",
                list = list("not_in").join(", ")
            )
        }
        "basic" => crate::tr!(l, "is {list}", "est {list}", list = list("in").join(", ")),
        "advanced" => {
            if let Some(op) = c.condition.get("op").and_then(Value::as_str) {
                return condition_words(op, c.condition.get("value").unwrap_or(&Value::Null), l);
            }
            let or = c.condition.get("logic").and_then(Value::as_str) == Some("or");
            let parts: Vec<String> = arr(c.condition.get("conditions"))
                .iter()
                .take(2)
                .map(|x| {
                    condition_words(
                        x.get("op").and_then(Value::as_str).unwrap_or("="),
                        x.get("value").unwrap_or(&Value::Null),
                        l,
                    )
                })
                .collect();
            match (parts.as_slice(), or) {
                ([a, b], true) => crate::tr!(l, "{a} or {b}", "{a} ou {b}", a, b),
                ([a, b], false) => crate::tr!(l, "{a} and {b}", "{a} et {b}", a, b),
                _ => parts.concat(),
            }
        }
        "topn" => {
            let n = c.condition.get("top").and_then(Value::as_u64).unwrap_or(0);
            let bottom = c.condition.get("direction").and_then(Value::as_str) == Some("bottom");
            let by = c
                .condition
                .get("by")
                .and_then(Value::as_str)
                .map(|b| b.trim_start_matches('[').trim_end_matches(']').to_string())
                .unwrap_or_default();
            if bottom {
                crate::tr!(l, "Bottom {n} by {by}", "Bas {n} par {by}", n, by)
            } else {
                crate::tr!(l, "Top {n} by {by}", "Haut {n} par {by}", n, by)
            }
        }
        "relative" => relative_words(c.condition.get("relative").unwrap_or(&Value::Null), l),
        "other" => l
            .t(
                "(a condition BIcraft keeps as written)",
                "(une condition conservée telle quelle)",
            )
            .into(),
        _ => all(),
    }
}

/// Whether two values are the same filter value (`100` = `100.0`; a date = its midnight).
pub fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::String(x), Value::String(y)) => {
            x == y || x.strip_suffix("T00:00:00") == Some(y) || y.strip_suffix("T00:00:00") == Some(x)
        }
        _ => a == b,
    }
}

/// Card `c` with the texts of its condition as the listed `values` spell them, when some are
/// spelled otherwise: `NORD` in a report's filter is the value `Nord` (`same`: the model's
/// language), which is then shown checked.
fn spelled(c: &Card, values: &[Value], same: TextIdentity) -> Option<Card> {
    let key = if c.condition.get("not_in").is_some() {
        "not_in"
    } else {
        "in"
    };
    let named = arr(c.condition.get(key));
    let listed: HashSet<&str> = values.iter().filter_map(Value::as_str).collect();
    if named.iter().filter_map(Value::as_str).all(|x| listed.contains(x)) {
        return None;
    }
    let by_key: HashMap<_, &str> = listed.iter().map(|t| (same.key(t), *t)).collect();
    let out: Vec<Value> = named
        .iter()
        .map(|x| match x.as_str().and_then(|s| by_key.get(&same.key(s))) {
            Some(t) => json!(t),
            None => x.clone(),
        })
        .collect();
    let mut card = c.clone();
    card.condition
        .as_object_mut()?
        .insert(key.into(), Value::Array(out));
    Some(card)
}

/// Whether value `v` is shown checked in a basic card.
pub fn checked(c: &Card, v: &Value) -> bool {
    if c.ty != "basic" {
        return true;
    }
    if let Some(not_in) = c.condition.get("not_in") {
        return !arr(Some(not_in)).iter().any(|x| same_value(x, v));
    }
    arr(c.condition.get("in")).iter().any(|x| same_value(x, v))
}

/// The edit a click on value `v` of a basic card makes: `Some(Ok(params))` for a `*.filter`
/// condition (`in` or `not_in`), `Some(Err(()))` to clear the card (every value selected again),
/// `None` for no change.
pub fn toggle_value(c: &Card, all: &[Value], v: &Value) -> Option<Result<Value, ()>> {
    let on = checked(c, v);
    if c.ty == "basic"
        && let Some(not_in) = c.condition.get("not_in")
    {
        let mut out: Vec<Value> = arr(Some(not_in)).to_vec();
        if on {
            out.push(v.clone());
        } else {
            out.retain(|x| !same_value(x, v));
        }
        return Some(if out.is_empty() {
            Err(())
        } else {
            Ok(json!({"not_in": out}))
        });
    }
    if c.ty != "basic" {
        // everything shown: unchecking one value excludes it
        return Some(Ok(json!({"not_in": [v.clone()]})));
    }
    let mut out: Vec<Value> = arr(c.condition.get("in")).to_vec();
    if on {
        out.retain(|x| !same_value(x, v));
    } else {
        out.push(v.clone());
    }
    if out.is_empty() {
        return Some(Err(()));
    }
    // every value picked: the same as no filter
    if !all.is_empty() && all.iter().all(|a| out.iter().any(|x| same_value(x, a))) {
        return Some(Err(()));
    }
    Some(Ok(json!({"in": out})))
}

/// A typed value of an advanced condition: a number for numbers, else the text.
fn typed(text: &str, numeric: bool) -> Value {
    let t = text.trim();
    if numeric
        && let Ok(x) = t.replace(',', ".").parse::<f64>()
        && x.is_finite()
    {
        return serde_json::Number::from_f64(x).map_or(Value::Null, Value::Number);
    }
    json!(t)
}

/// The condition of a draft as `*.filter` parameters; `Err` with the reason when it is not
/// complete.
pub fn draft_params(d: &Draft, numeric: bool, l: Lang) -> Result<Value, String> {
    match d.mode {
        Mode::Basic => Err(String::new()),
        Mode::Advanced => {
            let one = |op: &str, value: &str| -> Option<Value> {
                match op {
                    "" => None,
                    "blank" => Some(json!({"op": "=", "value": null})),
                    "not_blank" => Some(json!({"op": "<>", "value": null})),
                    _ if value.trim().is_empty() => None,
                    _ => Some(json!({"op": op, "value": typed(value, numeric)})),
                }
            };
            let a = one(&d.op1, &d.value1).ok_or_else(|| {
                l.t(
                    "Pick a condition and type its value.",
                    "Choisissez une condition et sa valeur.",
                )
                .to_string()
            })?;
            match one(&d.op2, &d.value2) {
                None => Ok(a),
                Some(b) => Ok(json!({"conditions": [a, b], "logic": if d.or { "or" } else { "and" }})),
            }
        }
        Mode::TopN => {
            let n: u64 = d.count.trim().parse().ok().filter(|n| *n >= 1).ok_or_else(|| {
                l.t("Type how many items to show.", "Indiquez le nombre d'éléments.")
                    .to_string()
            })?;
            if d.by.trim().is_empty() {
                return Err(l
                    .t(
                        "Add the field to rank by (By value).",
                        "Ajoutez le champ du classement (Par valeur).",
                    )
                    .to_string());
            }
            Ok(json!({"top": n, "by": d.by.trim(), "direction": if d.bottom { "bottom" } else { "top" }}))
        }
        Mode::RelativeDate | Mode::RelativeTime => {
            let this = d.rel_range == "this";
            let n: u64 = if this {
                1
            } else {
                d.rel_count
                    .trim()
                    .parse()
                    .ok()
                    .filter(|n| (1..=10_000).contains(n))
                    .ok_or_else(|| {
                        l.t(
                            "Type how many periods (1 to 10,000).",
                            "Indiquez le nombre de périodes (1 à 10 000).",
                        )
                        .to_string()
                    })?
            };
            let units = if d.mode == Mode::RelativeTime {
                REL_TIME_UNITS
            } else {
                REL_DATE_UNITS
            };
            if !units.iter().any(|u| u.0 == d.rel_unit) {
                return Err(l.t("Pick a period.", "Choisissez une période.").to_string());
            }
            let mut rel = json!({"range": d.rel_range, "count": n, "unit": d.rel_unit});
            if d.mode == Mode::RelativeDate && !this {
                rel["include_today"] = json!(d.rel_today);
            }
            Ok(json!({"relative": rel}))
        }
    }
}

/// The draft a card starts from: its own condition.
pub fn draft_of(c: &Card) -> Draft {
    let mut d = Draft {
        mode: match c.ty.as_str() {
            "advanced" => Mode::Advanced,
            "topn" => Mode::TopN,
            _ if c.kind != "column" => Mode::Advanced,
            _ => Mode::Basic,
        },
        op1: if c.kind == "column" {
            "contains".into()
        } else {
            ">".into()
        },
        count: "10".into(),
        rel_range: "last".into(),
        rel_count: "1".into(),
        rel_unit: "days".into(),
        rel_today: true,
        ..Draft::default()
    };
    let read = |x: &Value| -> (String, String) {
        let op = x.get("op").and_then(Value::as_str).unwrap_or("=");
        let v = x.get("value").unwrap_or(&Value::Null);
        match (op, v) {
            ("=", Value::Null) => ("blank".into(), String::new()),
            ("<>", Value::Null) => ("not_blank".into(), String::new()),
            (_, Value::String(s)) => (op.into(), s.clone()),
            (_, other) => (op.into(), other.to_string()),
        }
    };
    if c.ty == "advanced" {
        if c.condition.get("op").is_some() {
            (d.op1, d.value1) = read(&c.condition);
        } else {
            let list = arr(c.condition.get("conditions"));
            if let Some(a) = list.first() {
                (d.op1, d.value1) = read(a);
            }
            if let Some(b) = list.get(1) {
                (d.op2, d.value2) = read(b);
            }
            d.or = c.condition.get("logic").and_then(Value::as_str) == Some("or");
        }
    }
    if c.ty == "relative"
        && let Some(rel) = c.condition.get("relative")
    {
        d.rel_range = s(rel, "range").unwrap_or_else(|| "last".into());
        d.rel_count = rel.get("count").and_then(Value::as_u64).unwrap_or(1).to_string();
        d.rel_unit = s(rel, "unit").unwrap_or_else(|| "days".into());
        d.rel_today = rel.get("include_today").and_then(Value::as_bool).unwrap_or(true);
        d.mode = if REL_TIME_UNITS.iter().any(|u| u.0 == d.rel_unit) {
            Mode::RelativeTime
        } else {
            Mode::RelativeDate
        };
    }
    if c.ty == "topn" {
        d.count = c
            .condition
            .get("top")
            .and_then(Value::as_u64)
            .map_or_else(|| "10".into(), |n| n.to_string());
        d.bottom = c.condition.get("direction").and_then(Value::as_str) == Some("bottom");
        d.by = s(&c.condition, "by").unwrap_or_default();
    }
    d
}

/// Where a section's commands go: `{page?, visual?}`.
#[derive(Debug, Clone)]
struct Target {
    scope: Scope,
    page: Option<String>,
    visual: Option<String>,
    /// The section's sort mode, from the snapshot (`filter_sort`).
    sort: String,
}

impl Target {
    /// `filter.move`'s parameters for card `c` of this section, without where it goes ([`Target::taking`]).
    fn leaving(&self, c: &Card) -> Value {
        let mut p = self.order_params();
        p["field"] = json!(c.field);
        p
    }

    /// `filter.move`'s parameters for the card `from` names, coming here.
    fn taking(&self, from: &Value) -> Value {
        let mut p = from.clone();
        p["to_level"] = json!(self.scope.prefix());
        for (k, v) in [("to_page", &self.page), ("to_visual", &self.visual)] {
            if let Some(v) = v {
                p[k] = json!(v);
            }
        }
        p
    }

    /// `filter.order`'s parameters for this section.
    fn order_params(&self) -> Value {
        let mut p = json!({"level": self.scope.prefix()});
        if let Some(pg) = &self.page {
            p["page"] = json!(pg);
        }
        if let Some(v) = &self.visual {
            p["visual"] = json!(v);
        }
        p
    }

    fn params(&self, field: &str) -> Value {
        let mut p = json!({"field": field});
        if let Some(pg) = &self.page {
            p["page"] = json!(pg);
        }
        if let Some(v) = &self.visual {
            p["visual"] = json!(v);
        }
        p
    }

    /// The parameters that name card `c`: its field, or its name for a card without one
    /// (Include, Exclude: `visual.filter` and `visual.clear_filters` take `card`).
    fn card_params(&self, c: &Card) -> Value {
        if c.kind != "points" {
            return self.params(&c.field);
        }
        let mut p = self.params(&c.field);
        if let Some(o) = p.as_object_mut() {
            o.remove("field");
            o.insert("card".into(), json!(c.field));
        }
        p
    }

    fn key(&self, field: &str) -> String {
        format!(
            "{}:{}:{}:{field}",
            self.scope.prefix(),
            self.page.as_deref().unwrap_or(""),
            self.visual.as_deref().unwrap_or("")
        )
    }
}

/// A level's sort mode in the snapshot (`ascending` when absent).
fn sort_of(v: &Value) -> String {
    s(v, "filter_sort").unwrap_or_else(|| "ascending".into())
}

/// What a row asks for after the frame.
enum Act {
    Run(&'static str, Value),
    Values(String, String, String),
}

/// Runs command `id` as the pane's action (refused with the reason in the status bar).
fn exec(app: &mut App, id: &'static str, params: Value) {
    if let Err(why) = ribbon::state(app, id) {
        app.status = crate::tr!(app.lang, "Unavailable: {why}", "Indisponible : {why}", why);
        return;
    }
    app.run(Call { id, params }, Then::Nothing);
}

/// A reader's edit of a card as their own view state: `*.filter {…}` becomes `view.interact
/// {action: "filter", …}` and `*.clear_filters {…, keep_cards}` `filter_clear` (the engine finds
/// the level from `page` and `visual`, refuses a locked or hidden card, never changes the report).
pub fn reader_action(id: &str, params: Value) -> Option<Value> {
    let clear = matches!(
        id,
        "visual.clear_filters" | "page.clear_filters" | "report.clear_filters"
    );
    if !clear && !matches!(id, "visual.filter" | "page.filter" | "report.filter") {
        return None;
    }
    let Value::Object(mut o) = params else {
        return None;
    };
    // the reader only clears a condition (Desktop's eraser), never removes the card
    if clear && o.remove("keep_cards") != Some(Value::Bool(true)) {
        return None;
    }
    o.insert(
        "action".into(),
        json!(if clear { "filter_clear" } else { "filter" }),
    );
    Some(Value::Object(o))
}

/// Keeps the answer of a `column.values` call ([`Then::FilterValues`]).
pub fn values_answer(app: &mut App, field: &str, revision: u64, r: Result<Value, String>) {
    let (values, cut) = match r {
        Ok(v) => (
            arr(v.get("values")).iter().take(10_000).cloned().collect(),
            v.get("truncated").and_then(Value::as_bool).unwrap_or(false),
        ),
        Err(e) => {
            app.status = clip(&e, 300);
            (Vec::new(), false)
        }
    };
    app.filters
        .values
        .insert(field.to_string(), (revision, values, cut));
}

/// The pane (the leftmost of the three right panes).
pub fn pane(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    // the page's Filters pane format (page.format_filter_pane, the theme's defaults)
    let style = crate::filter_pane_ui::active_style(app);
    let pane_fg = style.pane.foreground.unwrap_or(t.text);
    let family = style.pane.family.clone();
    let mut collapse = false;
    let mut eye: Option<bool> = None;
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(l.t("Filters", "Filtres"))
                .font(crate::filter_pane_ui::font(
                    family.as_deref(),
                    style.pane.title_size.unwrap_or(14.0),
                    true,
                ))
                .color(pane_fg),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            collapse = widgets::icon_toggle_tinted(
                ui,
                if widgets::thumb(ui) {
                    Icon::Close
                } else {
                    Icon::ChevronRight
                },
                l.t("Collapse the Filters pane", "Réduire le volet Filtres"),
                true,
                false,
                style.pane.foreground,
            )
            .clicked();
            // Desktop's eye next to Filters: whether readers see the pane (a report setting)
            if !app.reads_only() {
                let shown = visible_to_readers(app);
                let can = ribbon::state(app, "report.settings");
                let (icon, tip) = if shown {
                    (
                        Icon::Eye,
                        l.t(
                            "Hide the Filters pane from readers",
                            "Masquer le volet Filtres aux lecteurs",
                        ),
                    )
                } else {
                    (
                        Icon::EyeOff,
                        l.t(
                            "Show the Filters pane to readers",
                            "Afficher le volet Filtres aux lecteurs",
                        ),
                    )
                };
                let r =
                    widgets::icon_toggle_tinted(ui, icon, tip, can.is_ok(), !shown, style.pane.foreground);
                if reason(r, l, &can).clicked() {
                    eye = Some(!shown);
                }
            }
        });
    });
    if let Some(visible) = eye {
        app.run(
            crate::actions::report_settings(json!({"filter_pane_visible": visible})),
            crate::app::Then::Nothing,
        );
    }
    if collapse {
        crate::panes::close_pane(app, crate::panes::Pane::Filters);
        return;
    }
    ui.add_space(4.0);
    // Desktop's Filters pane has a search box under its title, over the cards, unless the report
    // turns it off
    let search = search_enabled(app);
    if !search {
        app.filters.find.clear();
    }
    let mut find = crate::text_box::TextEdit::singleline(&mut app.filters.find)
        .hint_text(
            egui::RichText::new(l.t("Search", "Rechercher")).color(
                style
                    .pane
                    .foreground
                    .map_or(t.text_faint, |c| c.gamma_multiply(0.7)),
            ),
        )
        .font(crate::filter_pane_ui::font(
            family.as_deref(),
            style.pane.search_size.unwrap_or(13.0),
            false,
        ))
        .desired_width(ui.available_width());
    if let Some(c) = style.pane.input_box {
        find = find.background_color(c);
    }
    if let Some(c) = style.pane.foreground {
        find = find.text_color(c);
    }
    if search {
        let name = l.t("Search the filters", "Rechercher dans les filtres");
        ui.add(find)
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
        ui.add_space(4.0);
    }
    let Some(snap) = app.loaded.as_ref().map(|x| x.snap.clone()) else {
        return;
    };
    let revision = snap.get("revision").and_then(Value::as_u64).unwrap_or(0);
    let page = snap
        .pointer(&format!("/report/pages/{}", app.active_page()))
        .unwrap_or(&Value::Null);
    let page_name = s(page, "name");
    let sel = app
        .cmd
        .visual
        .clone()
        .filter(|v| page_name.as_deref() == Some(v.page.as_str()));
    let visual = sel.as_ref().and_then(|sel| {
        arr(page.get("visuals"))
            .iter()
            .find(|v| v.get("name").and_then(Value::as_str) == Some(sel.visual.as_str()))
    });
    let mut sections: Vec<(Target, Vec<Card>)> = Vec::new();
    if let (Some(sel), Some(v)) = (&sel, visual)
        && v.get("type").is_some_and(Value::is_string)
    {
        sections.push((
            Target {
                scope: Scope::Visual,
                page: Some(sel.page.clone()),
                visual: Some(sel.visual.clone()),
                sort: sort_of(v),
            },
            visual_cards(v),
        ));
    }
    if let Some(pg) = &page_name {
        sections.push((
            Target {
                scope: Scope::Page,
                page: Some(pg.clone()),
                visual: None,
                sort: sort_of(page),
            },
            cards_of(page.get("filters")),
        ));
    }
    sections.push((
        Target {
            scope: Scope::Report,
            page: None,
            visual: None,
            sort: snap
                .get("report")
                .map_or_else(|| "ascending".to_string(), sort_of),
        },
        cards_of(snap.pointer("/report/filters")),
    ));
    let states: Vec<(&'static str, Result<(), String>)> =
        COMMANDS.iter().map(|id| (*id, ribbon::state(app, id))).collect();
    let state = |id: &str| {
        states
            .iter()
            .find(|(x, _)| *x == id)
            .map_or_else(|| Err("not available".to_string()), |(_, s)| s.clone())
    };
    let payload = DragAndDrop::payload::<Drag>(ui.ctx()).map(|d| (*d).clone());
    let identity = TextIdentity::for_culture(snap.pointer("/model/culture").and_then(Value::as_str));
    // the snapshot's model says which columns are dates; a reader does not see hidden cards
    let reader = app.reads_only();
    let types = snap
        .pointer("/report/settings/allow_change_filter_types")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    for (_, cards) in &mut sections {
        mark_dates(cards, &snap);
        if reader {
            cards.retain(|c| !c.hidden);
        }
    }
    let mut acts: Vec<Act> = Vec::new();
    let defer = defer_of(&snap);
    let ui_state = &mut app.filters;
    if defer == Defer::Instantly {
        ui_state.queued.clear();
    }
    // query reduction's single Apply button: every waiting edit at once
    if defer == Defer::Single && !ui_state.queued.is_empty() {
        let n = ui_state.queued.len();
        let mut apply = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(if n == 1 {
                    l.t("1 change not applied", "1 changement non appliqué")
                        .to_string()
                } else {
                    crate::trn!(
                        l,
                        n,
                        ["{n} change not applied", "{n} changes not applied"],
                        ["{n} changement non appliqué", "{n} changements non appliqués"]
                    )
                })
                .color(pane_fg),
            );
            apply = ui.button(l.t("Apply all", "Tout appliquer")).clicked();
        });
        if apply {
            for (_, q) in std::mem::take(&mut ui_state.queued) {
                acts.push(Act::Run(q.id, q.params));
            }
        }
        ui.add_space(4.0);
    }
    // a reader adds no filter: no heading over an empty section, nor its drop slot
    if reader {
        sections.retain(|(_, cards)| !cards.is_empty());
        if sections.is_empty() {
            ui.label(
                egui::RichText::new(l.t(
                    "No filter on this page. Select a visual to see its filters.",
                    "Aucun filtre sur cette page. Sélectionnez un visuel pour voir les siens.",
                ))
                .color(pane_fg),
            );
        }
    }
    let q = bicraft_env::letters::searched(ui_state.find.trim());
    egui::ScrollArea::vertical()
        .id_salt("bicraft-filters-pane")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (target, cards) in &sections {
                // the search keeps the cards whose field matches it (a dragged field still adds
                // one: the slot below the list stays)
                let shown: Vec<Card> = if q.is_empty() {
                    cards.clone()
                } else {
                    cards
                        .iter()
                        .filter(|c| {
                            bicraft_env::letters::searched(&c.field).contains(&q)
                                || c.name
                                    .as_deref()
                                    .is_some_and(|n| bicraft_env::letters::searched(n).contains(&q))
                        })
                        .cloned()
                        .collect()
                };
                let edit = state(target.scope.filter_cmd());
                let clear = state(target.scope.clear_cmd());
                let order = state("filter.order");
                let cx = SectionCx {
                    target,
                    sections: &sections,
                    edit: &edit,
                    clear: &clear,
                    lang: l,
                    revision,
                    payload: payload.as_ref(),
                    reader,
                    types,
                    style: &style,
                    order: &order,
                    sort: &target.sort,
                    defer,
                    identity,
                };
                section(ui, &cx, &shown, ui_state, &mut acts);
                ui.add_space(10.0);
            }
        });
    for a in acts {
        match a {
            Act::Run(id, p) if reader => match reader_action(id, p) {
                Some(action) => app.interact(action),
                None => {
                    app.status = l
                        .t(
                            "Readers cannot change this.",
                            "Les lecteurs ne peuvent pas modifier ceci.",
                        )
                        .into()
                }
            },
            Act::Run(id, p) => exec(app, id, p),
            Act::Values(field, table, column) => {
                if ribbon::state(app, "column.values").is_ok() {
                    app.filters.asked.retain(|(_, r)| *r == revision);
                    app.filters.asked.insert((field.clone(), revision));
                    app.run(
                        Call {
                            id: "column.values",
                            params: json!({"table": table, "column": column}),
                        },
                        Then::FilterValues(field, revision),
                    );
                }
            }
        }
    }
}

struct SectionCx<'a> {
    target: &'a Target,
    /// Every section of the pane, for a card that goes to another.
    sections: &'a [(Target, Vec<Card>)],
    edit: &'a Result<(), String>,
    clear: &'a Result<(), String>,
    lang: Lang,
    revision: u64,
    payload: Option<&'a Drag>,
    /// A reader's pane: no lock or eye toggles; an unlocked card's edits are the reader's own
    /// (`view.interact` `filter` / `filter_clear`, [`reader_action`]).
    reader: bool,
    /// Whether a reader may change a card's filter type (the report's "Allow users to change
    /// filter types", `report.settings.allow_change_filter_types` in the snapshot).
    types: bool,
    /// The page's Filters pane format.
    style: &'a crate::filter_pane_ui::PaneStyle,
    /// Whether `filter.order` can run.
    order: &'a Result<(), String>,
    /// The section's sort mode (`ascending`, `descending`, `custom`).
    sort: &'a str,
    /// When a basic filter's change applies (query reduction).
    defer: Defer,
    /// Which texts are one value in the model's language.
    identity: TextIdentity,
}

fn section(
    ui: &mut Ui,
    cx: &SectionCx<'_>,
    cards: &[Card],
    st: &mut crate::filters_pane::FiltersUi,
    acts: &mut Vec<Act>,
) {
    let t = Tokens::get(ui.ctx());
    let l = cx.lang;
    let title = cx.target.scope.title(l);
    let top = ui.cursor().min.y;
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    let ps = &cx.style.pane;
    let title_rect = ui.painter().text(
        pos2(r.min.x, r.center().y),
        Align2::LEFT_CENTER,
        title,
        crate::filter_pane_ui::font(ps.family.as_deref(), ps.header_size.unwrap_or(12.0), true),
        ps.foreground.unwrap_or(t.text_dim),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, title));
    // the section's sort order (filterSortOrder): A to Z, Z to A or custom (cards dragged)
    if !cx.reader && cx.order.is_ok() && cards.iter().any(|c| c.own) {
        let words = |m: &str| match m {
            "descending" => l.t("Z to A", "De Z à A"),
            "custom" => l.t("Custom", "Personnalisé"),
            _ => l.t("A to Z", "De A à Z"),
        };
        let name = crate::tr!(l, "{title} sort order", "{title} ordre de tri", title);
        let mut picked = None;
        // right of the title, never over it (a long French title leaves a narrower list)
        let width = (r.max.x - title_rect.max.x - 8.0).clamp(56.0, 104.0);
        let sr = Rect::from_min_max(pos2(r.max.x - width, r.min.y - 1.0), pos2(r.max.x, r.max.y + 1.0));
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(sr)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| {
                let cr = egui::ComboBox::from_id_salt(("bicraft-filter-sort", cx.target.scope))
                    .selected_text(egui::RichText::new(words(cx.sort)).small())
                    .width(width - 8.0)
                    .show_ui(ui, |ui| {
                        for m in ["ascending", "descending", "custom"] {
                            if ui.selectable_label(cx.sort == m, words(m)).clicked() && cx.sort != m {
                                picked = Some(m);
                            }
                        }
                    });
                cr.response
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
            },
        );
        if let Some(m) = picked {
            let mut p = cx.target.order_params();
            p["sort"] = json!(m);
            acts.push(Act::Run("filter.order", p));
        }
    }
    let mut placed: Vec<(&Card, Rect)> = Vec::with_capacity(cards.len());
    for c in cards {
        let rect = card_ui(ui, cx, c, st, acts);
        placed.push((c, rect));
        ui.add_space(4.0);
    }
    drop_card(ui, cx, &placed, acts);
    // a card of another section, which may come here
    let moved = DragAndDrop::payload::<CardDrag>(ui.ctx())
        .filter(|d| d.scope != cx.target.scope && !cx.reader)
        .filter(|d| cx.order.is_ok() && (d.everywhere || cx.target.scope == Scope::Visual))
        .map(|d| (*d).clone());
    if cx.reader {
        return;
    }
    // the drop slot: a field dragged here adds an empty card
    let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let field = match cx.payload {
        Some(Drag::Field(f)) => Some(f),
        _ => None,
    };
    let can_take = cx.edit.is_ok() && field.is_some_and(|f| cx.target.scope == Scope::Visual || !f.measure)
        || moved.is_some();
    let area = Rect::from_min_max(pos2(slot.min.x, top), slot.max);
    let hovered = can_take && ui.rect_contains_pointer(area);
    let stroke = if hovered {
        Stroke::new(1.5, t.ring)
    } else {
        Stroke::new(1.0, t.border)
    };
    ui.painter().rect_stroke(
        slot.shrink2(vec2(0.0, 1.0)),
        CornerRadius::same(4),
        stroke,
        StrokeKind::Inside,
    );
    let slot_text = l.t("Add data fields here", "Ajoutez des champs ici");
    ui.painter().text(
        pos2(slot.min.x + 8.0, slot.center().y),
        Align2::LEFT_CENTER,
        slot_text,
        theme::font(11.0),
        t.text_faint,
    );
    let label = format!("{slot_text} ({title})");
    let sr = ui.interact(
        slot,
        ui.scope_id().with(("bicraft-filter-slot", cx.target.scope)),
        Sense::hover(),
    );
    sr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    if can_take {
        ui.painter().rect_stroke(
            area.expand(2.0),
            CornerRadius::same(5),
            Stroke::new(
                if hovered { 2.0 } else { 1.0 },
                if hovered { t.ring } else { t.accent_soft },
            ),
            StrokeKind::Outside,
        );
    }
    if hovered
        && let Some(d) = moved
        && ui.input(|i| i.pointer.any_released())
    {
        let _ = DragAndDrop::take_payload::<CardDrag>(ui.ctx());
        acts.push(Act::Run(MOVE, cx.target.taking(&d.from)));
        st.open.insert(cx.target.key(&d.field));
    } else if hovered
        && ui.input(|i| i.pointer.any_released())
        && let Some(Drag::Field(f)) = DragAndDrop::take_payload::<Drag>(ui.ctx()).map(|d| (*d).clone())
    {
        acts.push(Act::Run(cx.target.scope.filter_cmd(), cx.target.params(&f.text)));
        st.open.insert(cx.target.key(&f.text));
    }
    if let Err(why) = cx.edit {
        let _ = sr.on_hover_text(crate::tr!(l, "Read-only: {why}", "Lecture seule : {why}", why));
    }
}

/// Whether card `c` may filter a page or the report: a column's, without a top N (those stay on a visual).
fn goes_everywhere(c: &Card) -> bool {
    c.kind == "column" && c.ty != "topn"
}

/// The right-click menu of a card's header: to another section of the pane, as a drag takes it there.
fn move_menu(resp: &egui::Response, cx: &SectionCx<'_>, c: &Card, acts: &mut Vec<Act>) {
    let l = cx.lang;
    crate::keyboard::context_menu(resp, |ui| {
        ui.set_min_width(200.0);
        for (to, _) in cx.sections.iter().filter(|(t, _)| t.scope != cx.target.scope) {
            let text = match to.scope {
                Scope::Visual => l.t("Move to this visual", "Déplacer vers ce visuel"),
                Scope::Page => l.t("Move to this page", "Déplacer vers cette page"),
                Scope::Report => l.t("Move to all pages", "Déplacer vers toutes les pages"),
            };
            let ok = to.scope == Scope::Visual || goes_everywhere(c);
            let why = l.t(
                "A measure, a total or a top N filters a visual only.",
                "Une mesure, un total ou un N premiers ne filtre qu'un visuel.",
            );
            let r = ui.add_enabled(ok, egui::Button::new(text)).why(ok, why);
            if r.clicked() {
                acts.push(Act::Run(MOVE, to.taking(&cx.target.leaving(c))));
                ui.close();
            }
        }
    });
}

/// A card dragged over its own section: a line where it would go, and on release
/// `filter.order {field, to}` (the custom order), `to` counted among the section's own cards.
fn drop_card(ui: &mut Ui, cx: &SectionCx<'_>, placed: &[(&Card, Rect)], acts: &mut Vec<Act>) {
    let Some(d) = DragAndDrop::payload::<CardDrag>(ui.ctx()).map(|d| (*d).clone()) else {
        return;
    };
    if d.scope != cx.target.scope {
        return;
    }
    let Some(pos) = ui.ctx().pointer_interact_pos() else {
        return;
    };
    let own: Vec<Rect> = placed.iter().filter(|(c, _)| c.own).map(|(_, r)| *r).collect();
    let Some(from) = placed
        .iter()
        .filter(|(c, _)| c.own)
        .position(|(c, _)| c.field == d.field)
    else {
        return;
    };
    let area = own
        .iter()
        .fold(Rect::NOTHING, |a, r| a.union(*r))
        .expand2(vec2(0.0, 12.0));
    if !area.contains(pos) {
        return;
    }
    let ins = own.iter().filter(|r| r.center().y < pos.y).count();
    let y = match own.get(ins) {
        Some(r) => r.min.y - 2.0,
        None => own.last().map_or(area.max.y, |r| r.max.y + 2.0),
    };
    let t = Tokens::get(ui.ctx());
    ui.painter().hline(area.x_range(), y, Stroke::new(2.0, t.ring));
    if ui.input(|i| i.pointer.any_released()) {
        let to = if from < ins { ins.saturating_sub(1) } else { ins };
        if to != from {
            let mut p = cx.target.order_params();
            p["field"] = json!(d.field);
            p["to"] = json!(to);
            acts.push(Act::Run("filter.order", p));
        }
        let _ = DragAndDrop::take_payload::<CardDrag>(ui.ctx());
    }
}

/// One card; returns its rectangle.
fn card_ui(ui: &mut Ui, cx: &SectionCx<'_>, c: &Card, st: &mut FiltersUi, acts: &mut Vec<Act>) -> Rect {
    let t = Tokens::get(ui.ctx());
    let l = cx.lang;
    // a reader changes an unlocked card for themselves (Power BI's reading view); a locked one
    // stays read-only, its lock saying why
    let reader_edit = if c.locked {
        Err(l
            .t(
                "the report's author locked this filter",
                "l'auteur du rapport a verrouillé ce filtre",
            )
            .to_string())
    } else {
        Ok(())
    };
    let reader_cx = SectionCx {
        edit: &reader_edit,
        clear: &reader_edit,
        ..*cx
    };
    let cx = if cx.reader { &reader_cx } else { cx };
    // in the sheet of a phone the header and its eraser are as large as a thumb
    let thumb = widgets::thumb(ui);
    let key = cx.target.key(&c.field);
    let open = st.open.contains(&key);
    let label = card_label(c, l);
    let sum = summary(c, l);
    // Desktop's card states: Applied (a condition) or Available
    let cs = if c.ty != "none" {
        &cx.style.applied
    } else {
        &cx.style.available
    };
    let fg = cs.foreground.unwrap_or(t.text);
    let fg_dim = cs.foreground.unwrap_or(t.text_dim);
    let size = cs.text_size.unwrap_or(12.0);
    let stroke = match cs.border {
        Some(false) => Stroke::NONE,
        _ => Stroke::new(1.0, cs.border_color.unwrap_or(t.border)),
    };
    let frame = egui::Frame::NONE
        .fill(cs.background.unwrap_or(t.field_bg))
        .stroke(stroke)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(egui::Margin::same(6));
    // a card of the level's filterConfig is dragged to a new place in its section (an author's)
    // (an Include or Exclude card has no field to place it by)
    let draggable = c.own && c.kind != "points" && !cx.reader && cx.order.is_ok();
    frame
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // header: chevron, name and condition; the eraser and ×
            let (head, resp) = ui.allocate_exact_size(
                vec2(
                    ui.available_width(),
                    if thumb { crate::phone::THUMB } else { 34.0 },
                ),
                if draggable {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                },
            );
            if draggable && resp.dragged() && crate::press::drags(ui.ctx()) {
                DragAndDrop::set_payload(
                    ui.ctx(),
                    CardDrag {
                        scope: cx.target.scope,
                        field: c.field.clone(),
                        from: cx.target.leaving(c),
                        everywhere: goes_everywhere(c),
                    },
                );
            }
            if draggable && resp.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            let p = ui.painter();
            let ch = pos2(head.min.x + 6.0, head.min.y + 9.0);
            if open {
                widgets::chevron(p, ch, 3.5, fg);
            } else {
                p.line_segment(
                    [pos2(ch.x - 2.0, ch.y - 4.0), pos2(ch.x + 2.0, ch.y)],
                    Stroke::new(1.2, fg),
                );
                p.line_segment(
                    [pos2(ch.x + 2.0, ch.y), pos2(ch.x - 2.0, ch.y + 4.0)],
                    Stroke::new(1.2, fg),
                );
            }
            // the name stops short of the icons, the condition below takes the card's width: each
            // cut with an ellipsis where it does not fit, and shown whole on hover
            let text_min = head.min.x + 16.0;
            let name_font = crate::filter_pane_ui::font(cs.family.as_deref(), size, true);
            let sum_font = crate::filter_pane_ui::font(cs.family.as_deref(), (size - 1.0).max(6.0), false);
            let name = crate::pq_deps::fit_text(ui, &label, name_font.clone(), head.max.x - 94.0 - text_min);
            let side = if thumb { crate::phone::THUMB } else { 4.0 };
            let cond = crate::pq_deps::fit_text(ui, &sum, sum_font.clone(), head.max.x - side - text_min);
            let cut = name != label || cond != sum;
            p.with_clip_rect(head).text(
                pos2(text_min, head.min.y + 9.0),
                Align2::LEFT_CENTER,
                name,
                name_font,
                fg,
            );
            p.with_clip_rect(head).text(
                pos2(text_min, head.min.y + if thumb { 29.0 } else { 25.0 }),
                Align2::LEFT_CENTER,
                cond,
                sum_font,
                fg_dim,
            );
            let full = format!("{label} {sum}");
            resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &full));
            let resp = if cut {
                resp.on_hover_ui(|ui| {
                    ui.label(&label);
                    ui.label(&sum);
                })
            } else {
                resp
            };
            if draggable {
                move_menu(&resp, cx, c, acts);
            }
            if resp.clicked() {
                if open {
                    st.open.remove(&key);
                } else {
                    st.open.insert(key.clone());
                }
            }
            // the eraser: clear the condition, keep the card (Desktop's Include and Exclude cards have
            // none: they are removed, not cleared)
            if c.kind != "points" {
                let has_cond = c.ty != "none";
                let er = if thumb {
                    Rect::from_min_max(pos2(head.max.x - crate::phone::THUMB, head.min.y), head.max)
                } else {
                    Rect::from_center_size(pos2(head.max.x - 34.0, head.min.y + 10.0), vec2(18.0, 18.0))
                };
                let clear_tip = crate::tr!(
                    l,
                    "Clear filter on {label}",
                    "Effacer le filtre sur {label}",
                    label
                );
                let can_clear = cx.clear.is_ok() && has_cond;
                let err = ui.interact(
                    er,
                    ui.scope_id().with(("clear", &key)),
                    if can_clear { Sense::click() } else { Sense::hover() },
                );
                if err.hovered() && can_clear {
                    ui.painter().rect_filled(er, CornerRadius::same(4), t.pressed);
                }
                icons::paint(
                    ui.painter(),
                    er.shrink(if thumb { 14.0 } else { 3.0 }),
                    Icon::Undo,
                    fg_dim,
                    !can_clear,
                );
                err.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, can_clear, &clear_tip));
                let err = err.on_hover_text(&clear_tip);
                let err = if has_cond {
                    reason(err, l, cx.clear)
                } else {
                    err.why(false, l.t("No filter is set.", "Aucun filtre n'est défini."))
                };
                if err.clicked() && can_clear {
                    let mut p = cx.target.params(&c.field);
                    p["keep_cards"] = json!(true);
                    acts.push(Act::Run(cx.target.scope.clear_cmd(), p));
                }
            }
            lock_and_eye(ui, cx, c, head, &key, &label, acts);
            // ×: remove a card added by hand
            if !c.auto && !cx.reader && cx.clear.is_ok() {
                let xr = Rect::from_center_size(pos2(head.max.x - 12.0, head.min.y + 10.0), vec2(18.0, 18.0));
                let tip = crate::tr!(
                    l,
                    "Remove filter on {label}",
                    "Supprimer le filtre sur {label}",
                    label
                );
                let x = ui.interact(xr, ui.scope_id().with(("remove", &key)), Sense::click());
                if x.hovered() {
                    ui.painter().rect_filled(xr, CornerRadius::same(4), t.pressed);
                }
                icons::paint(ui.painter(), xr.shrink(4.0), Icon::Close, fg_dim, false);
                x.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &tip));
                if x.on_hover_text(&tip).clicked() {
                    acts.push(Act::Run(cx.target.scope.clear_cmd(), cx.target.card_params(c)));
                    st.open.remove(&key);
                }
            }
            if open {
                card_body(ui, cx, c, &key, st, acts);
            }
        })
        .response
        .rect
}

/// The lock and the eye of a card's header, as Desktop draws them on each card while editing:
/// a click locks the card for readers (or unlocks it), or hides it from them (or shows it), with
/// `*.filter {field, locked | hidden}`. A reader sees the lock of a locked card, not a toggle.
#[allow(clippy::too_many_arguments)]
fn lock_and_eye(
    ui: &mut Ui,
    cx: &SectionCx<'_>,
    c: &Card,
    head: Rect,
    key: &str,
    label: &str,
    acts: &mut Vec<Act>,
) {
    let t = Tokens::get(ui.ctx());
    let l = cx.lang;
    let card_fg = if c.ty != "none" {
        cx.style.applied.foreground
    } else {
        cx.style.available.foreground
    };
    let lock_rect = Rect::from_center_size(pos2(head.max.x - 56.0, head.min.y + 10.0), vec2(18.0, 18.0));
    let eye_rect = Rect::from_center_size(pos2(head.max.x - 78.0, head.min.y + 10.0), vec2(18.0, 18.0));
    if cx.reader {
        if c.locked {
            let r = ui.interact(lock_rect, ui.scope_id().with(("locked", key)), Sense::hover());
            icons::paint(
                ui.painter(),
                lock_rect.shrink(3.0),
                Icon::Lock,
                card_fg.unwrap_or(t.text_dim),
                false,
            );
            let tip = crate::tr!(l, "Locked filter: {label}", "Filtre verrouillé : {label}", label);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &tip));
            let _ = r.on_hover_text(&tip);
        }
        return;
    }
    let enabled = cx.edit.is_ok();
    let toggles: [(Rect, &str, bool, Icon, String, &str); 2] = [
        (
            lock_rect,
            "lock",
            c.locked,
            Icon::Lock,
            if c.locked {
                crate::tr!(
                    l,
                    "Unlock filter on {label}",
                    "Déverrouiller le filtre sur {label}",
                    label
                )
            } else {
                crate::tr!(
                    l,
                    "Lock filter on {label}",
                    "Verrouiller le filtre sur {label}",
                    label
                )
            },
            "locked",
        ),
        (
            eye_rect,
            "eye",
            c.hidden,
            if c.hidden { Icon::EyeOff } else { Icon::Eye },
            if c.hidden {
                crate::tr!(
                    l,
                    "Show filter on {label} to readers",
                    "Afficher le filtre sur {label} aux lecteurs",
                    label
                )
            } else {
                crate::tr!(
                    l,
                    "Hide filter on {label} from readers",
                    "Masquer le filtre sur {label} aux lecteurs",
                    label
                )
            },
            "hidden",
        ),
    ];
    for (rect, what, on, icon, tip, param) in toggles {
        let r = ui.interact(
            rect,
            ui.scope_id().with((what, key)),
            if enabled { Sense::click() } else { Sense::hover() },
        );
        if on {
            ui.painter().rect_filled(rect, CornerRadius::same(4), t.pressed);
        } else if r.hovered() && enabled {
            ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
        }
        // off: the faint outline icon; on: the full icon on a pressed background (the card's
        // font and icon colour when the report sets one)
        let color = match card_fg {
            Some(c) if on => c,
            Some(c) => c.gamma_multiply(0.7),
            None if on => t.text,
            None => t.text_faint,
        };
        icons::paint(ui.painter(), rect.shrink(3.0), icon, color, !enabled);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, &tip));
        let r = match cx.edit {
            Err(why) => r.on_hover_text(crate::tr!(l, "Read-only: {why}", "Lecture seule : {why}", why)),
            Ok(()) => r.on_hover_text(&tip),
        };
        if r.clicked() && enabled {
            let mut p = cx.target.card_params(c);
            p[param] = json!(!on);
            acts.push(Act::Run(cx.target.scope.filter_cmd(), p));
        }
    }
}

fn card_body(ui: &mut Ui, cx: &SectionCx<'_>, c: &Card, key: &str, st: &mut FiltersUi, acts: &mut Vec<Act>) {
    let l = cx.lang;
    let t = Tokens::get(ui.ctx());
    if c.kind == "points" {
        points_body(ui, c, l);
        return;
    }
    let enabled = cx.edit.is_ok();
    let column = c.kind == "column";
    let mut d = st.drafts.get(key).cloned().unwrap_or_else(|| draft_of(c));
    // the filter type
    let modes: Vec<(Mode, &str)> = {
        let mut m = Vec::new();
        if column {
            m.push((Mode::Basic, l.t("Basic filtering", "Filtrage de base")));
        }
        m.push((Mode::Advanced, l.t("Advanced filtering", "Filtrage avancé")));
        if column && cx.target.scope == Scope::Visual {
            m.push((Mode::TopN, l.t("Top N", "N premiers")));
        }
        if column && c.date {
            m.push((
                Mode::RelativeDate,
                l.t("Relative date filtering", "Filtrage de date relative"),
            ));
            m.push((
                Mode::RelativeTime,
                l.t("Relative time filtering", "Filtrage d'heure relative"),
            ));
        }
        // a reader keeps the card's type unless the report lets readers change it
        if cx.reader && !cx.types {
            let own = draft_of(c).mode;
            m.retain(|(x, _)| *x == own);
        }
        m
    };
    if !modes.iter().any(|(m, _)| *m == d.mode) {
        d.mode = modes.first().map_or(Mode::Advanced, |m| m.0);
    }
    ui.add_space(2.0);
    ui.label(
        egui::RichText::new(l.t("Filter type", "Type de filtre"))
            .size(11.0)
            .color(t.text_dim),
    );
    let shown = modes.iter().find(|(m, _)| *m == d.mode).map_or("", |m| m.1);
    let r = ui.add_enabled_ui(enabled, |ui| {
        let r = egui::ComboBox::from_id_salt(("bicraft-filter-type", key))
            .selected_text(shown)
            .width((ui.available_width() - 4.0).max(60.0))
            .show_ui(ui, |ui| {
                for (m, text) in &modes {
                    if ui.selectable_label(d.mode == *m, *text).clicked() {
                        d.mode = *m;
                    }
                }
            });
        let name = crate::tr!(
            l,
            "Filter type of {c}",
            "Type de filtre de {c}",
            c = card_label(c, l)
        );
        r.response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, &name));
    });
    reason(r.response, l, cx.edit);
    ui.add_space(4.0);
    let from = acts.len();
    match d.mode {
        Mode::Basic => basic_ui(ui, cx, c, key, st, acts),
        Mode::Advanced => advanced_ui(ui, cx, c, &mut d, acts),
        Mode::TopN => top_n_ui(ui, cx, c, &mut d, acts),
        Mode::RelativeDate | Mode::RelativeTime => relative_ui(ui, cx, c, &mut d, acts),
    }
    // query reduction's single Apply button: an advanced, Top N or relative card's Apply filter
    // waits in the pane too, until the pane's Apply all
    if cx.defer == Defer::Single && d.mode != Mode::Basic {
        queue_applied(cx, c, key, d.mode, st, acts, from);
        if st.queued.contains_key(key) {
            let t = Tokens::get(ui.ctx());
            ui.label(
                egui::RichText::new(cx.lang.t("Not applied", "Non appliqué"))
                    .size(11.0)
                    .color(t.text_dim),
            );
        }
    }
    st.drafts.insert(key.to_string(), d);
}

/// An Include or Exclude card's points, one per line, read-only as Desktop lists them (the card
/// is removed, locked or hidden from its header; its points are not edited).
fn points_body(ui: &mut Ui, c: &Card, l: Lang) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(2.0);
    for text in point_texts(c, l, 200) {
        let r = ui.label(egui::RichText::new(&text).size(11.0).color(t.text));
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ListItem, true, &text));
    }
}

/// Moves the card's filter edits pushed since `from` into the pane's waiting edits.
fn queue_applied(
    cx: &SectionCx<'_>,
    c: &Card,
    key: &str,
    mode: Mode,
    st: &mut FiltersUi,
    acts: &mut Vec<Act>,
    from: usize,
) {
    let filter_cmd = cx.target.scope.filter_cmd();
    let base = cx.target.params(&c.field);
    let ty = match mode {
        Mode::Advanced => "advanced",
        Mode::TopN => "topn",
        _ => "relative",
    };
    let pushed: Vec<Act> = acts.drain(from.min(acts.len())..).collect();
    for a in pushed {
        match a {
            Act::Run(id, p) if id == filter_cmd => {
                let mut condition = p.clone();
                if let (Some(o), Some(b)) = (condition.as_object_mut(), base.as_object()) {
                    o.retain(|k, _| !b.contains_key(k));
                }
                st.queued.insert(
                    key.to_string(),
                    Queued {
                        id,
                        params: p,
                        ty: ty.into(),
                        condition,
                    },
                );
            }
            other => acts.push(other),
        }
    }
}

fn basic_ui(ui: &mut Ui, cx: &SectionCx<'_>, c: &Card, key: &str, st: &mut FiltersUi, acts: &mut Vec<Act>) {
    let l = cx.lang;
    let t = Tokens::get(ui.ctx());
    let enabled = cx.edit.is_ok();
    // a waiting edit (query reduction's Apply buttons): the card as it will read once applied
    let waiting = st.queued.get(key).cloned();
    let shown_card;
    let c = match &waiting {
        Some(q) => {
            shown_card = Card {
                ty: q.ty.clone(),
                condition: q.condition.clone(),
                ..c.clone()
            };
            &shown_card
        }
        None => c,
    };
    let (Some(table), Some(column)) = (c.table.clone(), c.name.clone()) else {
        return;
    };
    // the values: asked once per revision, the last ones shown meanwhile
    let fresh = st.values.get(&c.field).is_some_and(|(r, _, _)| *r == cx.revision);
    if !fresh && !st.asked.contains(&(c.field.clone(), cx.revision)) {
        acts.push(Act::Values(c.field.clone(), table, column));
    }
    let search = st.search.entry(key.to_string()).or_default();
    let cs = if c.ty != "none" {
        &cx.style.applied
    } else {
        &cx.style.available
    };
    let mut edit = crate::text_box::TextEdit::singleline(search)
        .hint_text(l.t("Search", "Rechercher"))
        .desired_width(ui.available_width());
    if let Some(bg) = cs.input_box {
        edit = edit.background_color(bg);
    }
    let r = ui.add(edit);
    let name = crate::tr!(
        l,
        "Search the values of {c}",
        "Rechercher les valeurs de {c}",
        c = card_label(c, l)
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &name));
    let q = bicraft_env::letters::searched(search.trim());
    let Some((_, values, cut)) = st.values.get(&c.field) else {
        ui.label(egui::RichText::new(l.t("Reading the values…", "Lecture des valeurs…")).color(t.text_faint));
        return;
    };
    let respelled = spelled(c, values, cx.identity);
    let c = respelled.as_ref().unwrap_or(c);
    let all_on = values.iter().all(|v| checked(c, v));
    // nothing chosen shows every value: with one at a time, no value is on then
    let on_of = |v: &Value| checked(c, v) && !(c.single && c.ty == "none");
    let mut clicked: Option<Option<Value>> = None;
    let r = ui.add_enabled_ui(enabled, |ui| {
        let mut on = all_on;
        if !c.single {
            let r = ui.checkbox(&mut on, l.t("Select all", "Sélectionner tout"));
            if r.clicked() && !all_on {
                clicked = Some(None);
            }
        }
        let mut n = 0usize;
        for v in values {
            let text = value_text(v, l);
            if !q.is_empty() && !bicraft_env::letters::searched(&text).contains(&q) {
                continue;
            }
            n += 1;
            if n > MAX_SHOWN {
                ui.label(egui::RichText::new("…").color(t.text_faint));
                break;
            }
            let mut on = on_of(v);
            let text = clip(&text, MAX_LABEL);
            if c.single {
                if ui.radio(on, text).clicked() && !on {
                    clicked = Some(Some(v.clone()));
                }
            } else if ui.checkbox(&mut on, text).clicked() {
                clicked = Some(Some(v.clone()));
            }
        }
        if values.is_empty() {
            ui.label(egui::RichText::new(l.t("No values.", "Aucune valeur.")).color(t.text_faint));
        }
    });
    reason(r.response, l, cx.edit);
    if *cut {
        ui.label(
            egui::RichText::new(l.t(
                "Only the first values are listed.",
                "Seules les premières valeurs sont listées.",
            ))
            .size(11.0)
            .color(t.text_faint),
        );
    }
    let clear = || {
        let mut p = cx.target.params(&c.field);
        p["keep_cards"] = json!(true);
        Queued {
            id: cx.target.scope.clear_cmd(),
            params: p,
            ty: "none".into(),
            condition: Value::Null,
        }
    };
    let edit = match clicked {
        None => None,
        Some(None) => (c.ty != "none").then(clear),
        Some(Some(v)) => match one_value(c, &v).or_else(|| toggle_value(c, values, &v)) {
            None => None,
            Some(Err(())) => (c.ty != "none").then(clear),
            Some(Ok(cond)) => {
                let mut p = cx.target.params(&c.field);
                if let (Some(o), Some(x)) = (p.as_object_mut(), cond.as_object()) {
                    o.extend(x.clone());
                }
                Some(Queued {
                    id: cx.target.scope.filter_cmd(),
                    params: p,
                    ty: "basic".into(),
                    condition: cond,
                })
            }
        },
    };
    if let Some(q) = edit {
        if cx.defer == Defer::Instantly {
            acts.push(Act::Run(q.id, q.params));
        } else {
            st.queued.insert(key.to_string(), q);
        }
    }
    if !cx.reader && c.kind == "column" {
        single_row(ui, cx, c, values, acts);
    }
    // the waiting edit: said in words, applied by the card's own Apply filter (per card) or by
    // the pane's Apply all (single button)
    if cx.defer != Defer::Instantly && st.queued.contains_key(key) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(l.t("Not applied", "Non appliqué"))
                    .size(11.0)
                    .color(t.text_dim),
            );
            if cx.defer == Defer::PerCard
                && reason(
                    ui.add_enabled(
                        enabled,
                        egui::Button::new(l.t("Apply filter", "Appliquer le filtre")),
                    ),
                    l,
                    cx.edit,
                )
                .clicked()
                && let Some(q) = st.queued.remove(key)
            {
                acts.push(Act::Run(q.id, q.params));
            }
        });
    }
}

/// The condition of a card that takes one value at a time, once `v` is chosen.
fn one_value(c: &Card, v: &Value) -> Option<Result<Value, ()>> {
    c.single.then(|| Ok(json!({"in": [v]})))
}

/// Require single selection, under the values: with several chosen, the first of them stays.
fn single_row(ui: &mut Ui, cx: &SectionCx<'_>, c: &Card, values: &[Value], acts: &mut Vec<Act>) {
    let l = cx.lang;
    let mut on = c.single;
    let text = l.t("Require single selection", "Exiger une sélection unique");
    let r = ui.add_enabled(cx.edit.is_ok(), egui::Checkbox::new(&mut on, text));
    let name = format!("{text} ({})", card_label(c, l));
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, cx.edit.is_ok(), on, &name));
    let r = reason(r, l, cx.edit);
    if r.clicked() && cx.edit.is_ok() {
        let mut p = cx.target.params(&c.field);
        p["single_select"] = json!(on);
        let chosen = values.iter().filter(|v| checked(c, v));
        if on
            && c.ty == "basic"
            && let Some(first) = chosen.clone().next()
            && (chosen.count() > 1 || c.condition.get("not_in").is_some())
        {
            p["in"] = json!([first]);
        }
        acts.push(Act::Run(cx.target.scope.filter_cmd(), p));
    }
}

fn op_combo(ui: &mut Ui, id: (&str, &str, u8), op: &mut String, l: Lang, numeric: bool, label: &str) {
    let shown = if op.is_empty() {
        String::new()
    } else {
        op_words(op, l)
    };
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width((ui.available_width() - 4.0).max(60.0))
        .show_ui(ui, |ui| {
            if id.2 == 2
                && ui
                    .selectable_label(op.is_empty(), l.t("(none)", "(aucune)"))
                    .clicked()
            {
                op.clear();
            }
            for (code, en, fr, _) in OPS {
                let text_op = matches!(
                    *code,
                    "contains" | "not_contains" | "starts_with" | "not_starts_with"
                );
                if numeric && text_op {
                    continue;
                }
                if ui.selectable_label(op == code, l.t(en, fr)).clicked() {
                    *op = (*code).to_string();
                }
            }
        });
    r.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
}

fn needs_value(op: &str) -> bool {
    !op.is_empty() && OPS.iter().find(|o| o.0 == op).is_none_or(|o| o.3)
}

fn advanced_ui(ui: &mut Ui, cx: &SectionCx<'_>, c: &Card, d: &mut Draft, acts: &mut Vec<Act>) {
    let l = cx.lang;
    let t = Tokens::get(ui.ctx());
    let enabled = cx.edit.is_ok();
    let numeric = c.kind != "column" || c.condition.get("value").is_some_and(Value::is_number);
    let name = card_label(c, l);
    let r = ui.add_enabled_ui(enabled, |ui| {
        ui.label(
            egui::RichText::new(l.t(
                "Show items when the value",
                "Afficher les éléments dont la valeur",
            ))
            .size(11.0)
            .color(t.text_dim),
        );
        let key = c.field.as_str();
        op_combo(
            ui,
            ("bicraft-op", key, 1),
            &mut d.op1,
            l,
            numeric && c.kind != "column",
            &crate::tr!(l, "Condition 1 {name}", "Condition 1 {name}", name),
        );
        if needs_value(&d.op1) {
            let r = ui.add(
                crate::text_box::TextEdit::singleline(&mut d.value1).desired_width(ui.available_width()),
            );
            let lbl = crate::tr!(l, "Value 1 {name}", "Valeur 1 {name}", name);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &lbl));
        }
        ui.horizontal(|ui| {
            ui.radio_value(&mut d.or, false, l.t("And", "Et"));
            ui.radio_value(&mut d.or, true, l.t("Or", "Ou"));
        });
        op_combo(
            ui,
            ("bicraft-op", key, 2),
            &mut d.op2,
            l,
            numeric && c.kind != "column",
            &crate::tr!(l, "Condition 2 {name}", "Condition 2 {name}", name),
        );
        if needs_value(&d.op2) {
            let r = ui.add(
                crate::text_box::TextEdit::singleline(&mut d.value2).desired_width(ui.available_width()),
            );
            let lbl = crate::tr!(l, "Value 2 {name}", "Valeur 2 {name}", name);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &lbl));
        }
        apply_row(ui, cx, c, d, numeric, acts);
    });
    reason(r.response, l, cx.edit);
}

fn top_n_ui(ui: &mut Ui, cx: &SectionCx<'_>, c: &Card, d: &mut Draft, acts: &mut Vec<Act>) {
    let l = cx.lang;
    let t = Tokens::get(ui.ctx());
    let enabled = cx.edit.is_ok();
    let name = card_label(c, l);
    let r = ui.add_enabled_ui(enabled, |ui| {
        ui.label(
            egui::RichText::new(l.t("Show items", "Afficher les éléments"))
                .size(11.0)
                .color(t.text_dim),
        );
        ui.horizontal(|ui| {
            ui.radio_value(&mut d.bottom, false, l.t("Top", "Haut"));
            ui.radio_value(&mut d.bottom, true, l.t("Bottom", "Bas"));
            let r = ui.add(crate::text_box::TextEdit::singleline(&mut d.count).desired_width(48.0));
            let lbl = crate::tr!(
                l,
                "Number of items of {name}",
                "Nombre d'éléments de {name}",
                name
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &lbl));
        });
        ui.label(
            egui::RichText::new(l.t("By value", "Par valeur"))
                .size(11.0)
                .color(t.text_dim),
        );
        let r = ui.add(
            crate::text_box::TextEdit::singleline(&mut d.by)
                .hint_text(l.t("Add data fields here", "Ajoutez des champs ici"))
                .desired_width(ui.available_width()),
        );
        let lbl = crate::tr!(l, "By value of {name}", "Par valeur de {name}", name);
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &lbl));
        // a measure or a number column dragged here (a measure alone where implicit ones are discouraged)
        if let Some(Drag::Field(f)) = cx.payload
            && (f.measure || !f.measures_only)
        {
            let target = r.rect.expand(4.0);
            let over = ui.rect_contains_pointer(target);
            ui.painter().rect_stroke(
                target,
                CornerRadius::same(4),
                Stroke::new(
                    if over { 2.0 } else { 1.0 },
                    if over { t.ring } else { t.accent_soft },
                ),
                StrokeKind::Outside,
            );
            if over
                && ui.input(|i| i.pointer.any_released())
                && DragAndDrop::take_payload::<Drag>(ui.ctx()).is_some()
            {
                d.by = by_text(f);
            }
        }
        apply_row(ui, cx, c, d, true, acts);
    });
    reason(r.response, l, cx.edit);
}

/// A combo box over `(code, text)` choices, labelled `label` for the accessibility tree.
fn choice_combo(ui: &mut Ui, id: (&str, &str), list: &[(&str, &str)], value: &mut String, label: &str) {
    let shown = list.iter().find(|x| x.0 == value).map_or(value.as_str(), |x| x.1);
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width((ui.available_width() - 4.0).max(60.0))
        .show_ui(ui, |ui| {
            for (code, text) in list {
                if ui.selectable_label(value == code, *text).clicked() {
                    *value = (*code).to_string();
                }
            }
        });
    r.response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
}

/// Relative date and relative time filtering: is in the last / this / next, N, the period,
/// Include today (dates), applied with Apply filter.
fn relative_ui(ui: &mut Ui, cx: &SectionCx<'_>, c: &Card, d: &mut Draft, acts: &mut Vec<Act>) {
    let l = cx.lang;
    let t = Tokens::get(ui.ctx());
    let enabled = cx.edit.is_ok();
    let name = card_label(c, l);
    let time = d.mode == Mode::RelativeTime;
    let units = if time { REL_TIME_UNITS } else { REL_DATE_UNITS };
    if !units.iter().any(|u| u.0 == d.rel_unit) {
        d.rel_unit = units.first().map_or("days", |u| u.0).to_string();
    }
    if !REL_RANGES.contains(&d.rel_range.as_str()) {
        d.rel_range = "last".into();
    }
    let r = ui.add_enabled_ui(enabled, |ui| {
        ui.label(
            egui::RichText::new(l.t(
                "Show items when the value",
                "Afficher les éléments dont la valeur",
            ))
            .size(11.0)
            .color(t.text_dim),
        );
        let key = c.field.as_str();
        choice_combo(
            ui,
            ("bicraft-rel-range", key),
            &REL_RANGES.map(|r| (r, range_words(r, l)[0])),
            &mut d.rel_range,
            &crate::tr!(l, "Range of {name}", "Plage de {name}", name),
        );
        let [_, between, after] = range_words(&d.rel_range, l);
        ui.horizontal(|ui| {
            if d.rel_range != "this" {
                let r = ui.add(crate::text_box::TextEdit::singleline(&mut d.rel_count).desired_width(48.0));
                let lbl = crate::tr!(
                    l,
                    "Number of periods of {name}",
                    "Nombre de périodes de {name}",
                    name
                );
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &lbl));
                widgets::words(ui, between);
            }
            let units: Vec<(&str, &str)> = units.iter().map(|u| (u.0, l.t(u.1, u.2))).collect();
            choice_combo(
                ui,
                ("bicraft-rel-unit", key),
                &units,
                &mut d.rel_unit,
                &crate::tr!(l, "Period of {name}", "Période de {name}", name),
            );
        });
        // the list of periods takes the row's width
        widgets::words(ui, after);
        if !time && d.rel_range != "this" {
            let r = ui.checkbox(&mut d.rel_today, l.t("Include today", "Inclure aujourd'hui"));
            let lbl = crate::tr!(l, "Include today ({name})", "Inclure aujourd'hui ({name})", name);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, d.rel_today, &lbl));
        }
        apply_row(ui, cx, c, d, false, acts);
    });
    reason(r.response, l, cx.edit);
}

/// How a field dropped on Top N's By value is ranked: a measure as is, a column summed (counted
/// when it is not a number).
pub fn by_text(f: &Field) -> String {
    if f.measure {
        measure_text(&f.name)
    } else if f.numeric {
        format!("Sum({})", column_text(&f.table, &f.name))
    } else {
        format!("Count({})", column_text(&f.table, &f.name))
    }
}

fn apply_row(ui: &mut Ui, cx: &SectionCx<'_>, c: &Card, d: &Draft, numeric: bool, acts: &mut Vec<Act>) {
    let l = cx.lang;
    let ready = draft_params(d, numeric, l);
    let label = crate::tr!(
        l,
        "Apply filter on {c}",
        "Appliquer le filtre sur {c}",
        c = card_label(c, l)
    );
    // the pane's checkbox and Apply colour (page.format_filter_pane), its text in the more
    // legible of black and white
    let button = match cx.style.pane.checkbox {
        Some(fill) => {
            let white = egui::Color32::WHITE;
            let black = egui::Color32::BLACK;
            let ink = if theme::contrast(fill, white) >= theme::contrast(fill, black) {
                white
            } else {
                black
            };
            egui::Button::new(egui::RichText::new(l.t("Apply filter", "Appliquer le filtre")).color(ink))
                .fill(fill)
        }
        None => egui::Button::new(l.t("Apply filter", "Appliquer le filtre")),
    };
    let b = ui.add_enabled(ready.is_ok(), button);
    b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ready.is_ok(), &label));
    let b = match &ready {
        Err(why) if !why.is_empty() => b.why_disabled(why),
        _ => b,
    };
    if b.clicked()
        && let Ok(cond) = ready
    {
        let mut p = cx.target.params(&c.field);
        if let (Some(o), Some(x)) = (p.as_object_mut(), cond.as_object()) {
            o.extend(x.clone());
        }
        acts.push(Act::Run(cx.target.scope.filter_cmd(), p));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(ty: &str, condition: Value) -> Card {
        Card {
            field: "Sales[Category]".into(),
            kind: "column".into(),
            table: Some("Sales".into()),
            name: Some("Category".into()),
            ty: ty.into(),
            condition,
            auto: false,
            hidden: false,
            locked: false,
            date: false,
            own: true,
            single: false,
        }
    }

    #[test]
    fn a_language_puts_the_value_where_it_wants() {
        let ja = Lang::of_file("ja");
        let between = card(
            "advanced",
            json!({"logic": "and", "conditions": [{"op": ">", "value": 10}, {"op": "<", "value": 20}]}),
        );
        assert_eq!(
            summary(&between, Lang::En),
            "is greater than 10 and is less than 20"
        );
        assert!(summary(&between, ja).starts_with("10"));
        let mut sum = card("basic", Value::Null);
        sum.kind = "aggregation".into();
        sum.field = "Sum(Sales[Amount])".into();
        sum.name = Some("Amount".into());
        assert_eq!(card_label(&sum, Lang::En), "Sum of Amount");
        assert!(card_label(&sum, ja).starts_with("Amount"));
        // the ellipsis of a long list stays in the list, not after the verb
        let long = card("basic", json!({"in": [1, 2, 3, 4, 5, 6, 7]}));
        assert_eq!(summary(&long, Lang::En), "is 1, 2, 3, 4, 5, 6, …");
    }

    #[test]
    fn summaries_use_desktops_words() {
        let l = Lang::En;
        assert_eq!(summary(&card("none", Value::Null), l), "is (All)");
        assert_eq!(
            summary(&card("basic", json!({"in": ["Wheels", "Toys"]})), l),
            "is Wheels, Toys"
        );
        assert_eq!(
            summary(&card("basic", json!({"not_in": [null]})), l),
            "is not (Blank)"
        );
        assert_eq!(
            summary(
                &card(
                    "advanced",
                    json!({"conditions": [{"op": ">", "value": 10}, {"op": "<", "value": 20}], "logic": "and"})
                ),
                l
            ),
            "is greater than 10 and is less than 20"
        );
        assert_eq!(
            summary(&card("advanced", json!({"op": "=", "value": null})), l),
            "is blank"
        );
        assert_eq!(
            summary(
                &card("topn", json!({"top": 3, "by": "[Total]", "direction": "top"})),
                l
            ),
            "Top 3 by Total"
        );
        assert_eq!(
            summary(&card("basic", json!({"in": ["2024-01-31T00:00:00"]})), l),
            "is 2024-01-31"
        );
    }

    #[test]
    fn a_click_on_a_value_is_the_right_condition() {
        let all = vec![json!("Games"), json!("Toys"), json!("Wheels")];
        let none = card("none", Value::Null);
        // everything shown: unchecking one excludes it
        assert_eq!(
            toggle_value(&none, &all, &json!("Toys")),
            Some(Ok(json!({"not_in": ["Toys"]})))
        );
        // a list: add, remove; empty or complete is no filter
        let some = card("basic", json!({"in": ["Toys"]}));
        assert_eq!(
            toggle_value(&some, &all, &json!("Games")),
            Some(Ok(json!({"in": ["Toys", "Games"]})))
        );
        assert_eq!(toggle_value(&some, &all, &json!("Toys")), Some(Err(())));
        let two = card("basic", json!({"in": ["Toys", "Games"]}));
        assert_eq!(toggle_value(&two, &all, &json!("Wheels")), Some(Err(())));
        // excluded values: checking one back
        let not = card("basic", json!({"not_in": ["Toys", "Games"]}));
        assert_eq!(
            toggle_value(&not, &all, &json!("Toys")),
            Some(Ok(json!({"not_in": ["Games"]})))
        );
        let one = card("basic", json!({"not_in": ["Toys"]}));
        assert_eq!(toggle_value(&one, &all, &json!("Toys")), Some(Err(())));
        assert!(checked(&one, &json!("Games")) && !checked(&one, &json!("Toys")));
        // a value the report's filter spells otherwise is the one listed, by the model's language
        let turkish = TextIdentity::for_culture(Some("tr-TR"));
        let words = [json!("ILIK"), json!("ilik")];
        let named = card("basic", json!({"in": ["ılık"]}));
        let shown = spelled(&named, &words, turkish).unwrap();
        assert!(checked(&shown, &words[0]) && !checked(&shown, &words[1]));
        assert_eq!(toggle_value(&shown, &words, &words[0]), Some(Err(())));
        let listed = card("basic", json!({"in": ["ILIK"]}));
        assert_eq!(spelled(&listed, &words, turkish), None);
        // numbers and dates as the engine spells them
        assert!(same_value(&json!(100), &json!(100.0)));
        assert!(same_value(&json!("2024-01-31T00:00:00"), &json!("2024-01-31")));
    }

    #[test]
    fn drafts_become_parameters() {
        let l = Lang::En;
        let c = card(
            "advanced",
            json!({"conditions": [{"op": "contains", "value": "o"}, {"op": "=", "value": null}], "logic": "or"}),
        );
        let d = draft_of(&c);
        assert_eq!(d.mode, Mode::Advanced);
        assert_eq!(
            (d.op1.as_str(), d.value1.as_str(), d.op2.as_str(), d.or),
            ("contains", "o", "blank", true)
        );
        assert_eq!(
            draft_params(&d, false, l).unwrap(),
            json!({"conditions": [{"op": "contains", "value": "o"}, {"op": "=", "value": null}], "logic": "or"})
        );
        let mut n = Draft {
            mode: Mode::Advanced,
            op1: ">".into(),
            value1: "12,5".into(),
            ..Draft::default()
        };
        assert_eq!(
            draft_params(&n, true, l).unwrap(),
            json!({"op": ">", "value": 12.5})
        );
        n.value1.clear();
        assert!(draft_params(&n, true, l).is_err());
        let top = Draft {
            mode: Mode::TopN,
            count: "3".into(),
            by: "[Total]".into(),
            bottom: true,
            ..Draft::default()
        };
        assert_eq!(
            draft_params(&top, true, l).unwrap(),
            json!({"top": 3, "by": "[Total]", "direction": "bottom"})
        );
        assert!(
            draft_params(
                &Draft {
                    by: String::new(),
                    ..top
                },
                true,
                l
            )
            .is_err()
        );
        let back = draft_of(&card(
            "topn",
            json!({"top": 5, "by": "[Total]", "direction": "top"}),
        ));
        assert_eq!(
            (back.mode, back.count.as_str(), back.by.as_str(), back.bottom),
            (Mode::TopN, "5", "[Total]", false)
        );
    }

    #[test]
    fn a_visual_lists_its_bound_fields_as_cards() {
        let v = json!({"fields": [
            {"role": "Category", "kind": "column", "table": "Sales", "name": "Category", "text": "Sales[Category]"},
            {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total", "text": "[Total]"},
            {"role": "Rows", "kind": "hierarchy_level", "text": "x"}],
            "filters": [{"field": "Sales[Category]", "kind": "column", "table": "Sales", "column": "Category",
                         "type": "basic", "condition": {"in": ["Toys"]}, "how_created": "User"}]});
        let cards = visual_cards(&v);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].ty, "basic");
        assert!(!cards[0].auto);
        assert_eq!((cards[1].field.as_str(), cards[1].auto), ("[Total]", true));
        // hostile input: nothing breaks
        for bad in [json!(null), json!({"fields": 3, "filters": [1, {"field": 2}]})] {
            let _ = visual_cards(&bad);
        }
    }
}
