//! The Report view's task panes on the right, as in Power BI Desktop (docs/dev/interface.md, "The window's layout"
//! §5, §12):
//!
//! - **Data** (the rightmost): a search box, a toggle for hidden objects, and the model's tables
//!   with their columns, measures (the calculator glyph), hierarchies and levels, grouped by
//!   display folder. Every field can be dragged; its box, with a visual selected, adds it to the
//!   visual's default role (or removes it); its right-click menu has New measure, Rename,
//!   Delete from model and Hide / Unhide, Add to filters and (a column) Add to drillthrough, a
//!   table's also New column, Mark as date table, Unhide all, Expand all, Collapse all and (not
//!   on a calculated table) Incremental refresh and Edit query; a display folder's New measure
//!   (into the folder), Rename (a name field in the tree), Delete folder (one `column.set`,
//!   `measure.set` or `hierarchy.set` per object inside) and Unhide all. Unhide all is one
//!   `model.set_properties`, so one undo step.
//! - **Build** (Desktop's Visualizations pane) for the visual selected on the canvas, with
//!   Desktop's two sub-tabs at its top: **Build visual**, its type (a picker over the snapshot's
//!   `report.visual_types`) and one well per data role of the type (the snapshot's `roles`), each
//!   listing its fields with the aggregation of a column, a remove button, and drag to reorder or
//!   to move to another well; **Format visual**, the formatting cards (`crate::format_pane`).
//!
//! Drag and drop: a field onto a well is `visual.bind` at the drop position; onto a visual on the
//! canvas, `visual.bind` to that visual's default role; a well's field onto a well is
//! `visual.move_field`, anywhere else `visual.unbind`. Drop targets light up while dragging.
//! Every edit is an engine command (one undo step), so the page re-renders from the next
//! snapshot; a reader, or a command the session cannot run, leaves the panes read-only with the
//! reason as tooltip. Open or collapsed and the widths are UI preferences
//! ([`crate::prefs::PanePrefs`]).

use std::collections::BTreeSet;

use egui::{Align2, CornerRadius, DragAndDrop, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::keyboard;
use crate::prefs::{FILTERS_FROM_WIDTH, PANE_WIDTHS};
use crate::ribbon::{self, VisualSel};
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// Height of a row of the field list and of a well's field.
const ROW_H: f32 = 22.0;
/// Indent of each level of the field list.
const INDENT: f32 = 14.0;
/// Width of a collapsed pane.
const STRIP_W: f32 = 30.0;
/// The least share of the room between the view rail and the panes' rail the page keeps, whatever
/// the panes open: about 40 %, a little under, so that the three panes open by default still fit
/// beside it in a window 1280 wide.
const PAGE_SHARE: f32 = 0.385;
/// Most fields the field list draws per table (the snapshot caps them too).
const MAX_ITEMS: usize = 2000;
/// Longest name drawn (characters).
const MAX_LABEL: usize = 60;

/// The commands the panes run (the coverage test reads it).
pub const COMMANDS: &[&str] = &[
    "visual.bind",
    "model.refresh",
    "visual.bind_hierarchy",
    "visual.rename_field",
    "visual.show_value_as",
    "visual.show_items_no_data",
    "visual.add_sparkline",
    "visual.edit_sparkline",
    "visual.add",
    "visual.unbind",
    "visual.move_field",
    "visual.set_aggregation",
    "visual.set_type",
    crate::heat_grid_ui::COMMAND,
    "measure.add",
    "table.rename",
    "table.entered_data",
    "column.rename",
    "column.group",
    "column.set_value_styles",
    "measure.quick",
    "measure.rename",
    "hierarchy.set",
    "table.set",
    "table.set_refresh_policy",
    "table.set_aggregations",
    "column.set",
    "measure.set",
    "tmdl.script",
    "model.lineage",
    "column.add",
    "table.remove",
    "column.remove",
    "measure.remove",
    // those of a measure the report keeps
    "report_measure.set",
    "report_measure.remove",
    // the Data pane's Add to filters, Add to drillthrough and a table's Edit query (G166)
    "visual.filter",
    "page.filter",
    "report.filter",
    "page.set_type",
    "query.list",
    // Unhide all, one command (G190)
    UNHIDE,
];

/// The command Unhide all runs: one `model.set_properties` over the hidden objects, so one undo
/// step (G190).
pub(crate) const UNHIDE: &str = "model.set_properties";

/// The panes' view state (pure UI: never sent anywhere).
#[derive(Debug, Default)]
pub struct PanesUi {
    /// The Data pane's search text.
    pub search: String,
    /// Hidden tables, columns, measures and hierarchies are listed (dimmed).
    pub show_hidden: bool,
    /// The tree nodes expanded: `t:<table>`, `f:<table>/<folder>`, `h:<table>/<hierarchy>`.
    pub open: BTreeSet<String>,
    /// A well's field being renamed.
    pub renaming: Option<Rename>,
    /// How many moments the date columns on an axis have.
    pub moments: crate::date_axis::Moments,
    /// The Data pane's display folder being renamed (its name field in the tree).
    pub folder_edit: Option<FolderEdit>,
    /// A display folder's New folder or Rename dialog ([`crate::folder_menu`]).
    pub folder_dialog: Option<crate::folder_menu::Dialog>,
    /// The Build pane's sub-tab and its Format visual tab (`crate::format_pane`).
    pub format: crate::format_pane::FormatUi,
    /// The Data pane's field trees and what the search keeps of them ([`DataTrees`]).
    trees: DataTrees,
    /// The panes open, the last one asked for first: the first ones keep their place when the
    /// window is too narrow for all ([`fit`]).
    recent: Vec<Pane>,
    /// The panes open that wait on the rail for a wider window.
    folded: Vec<Pane>,
    /// The width the panes shown leave free before the page reaches its least share (negative:
    /// the one pane shown is wider than its place).
    spare: f32,
    /// The widths of the Performance analyzer and of the Problems pane when last drawn (the
    /// preferences keep the other panes').
    perf_width: Option<f32>,
    problems_width: Option<f32>,
    /// The width the page gives its Filters pane, and the one the person dragged it to instead: for the
    /// session, and until the page's own changes.
    filters_dragged: Option<(f32, f32)>,
    /// The reader opened the Filters pane on a page without a filter ([`pane_open`]).
    pub filters_asked: bool,
    /// The window is narrower than [`FILTERS_FROM_WIDTH`] ([`pane_open`]).
    narrow: bool,
    /// The window is narrower than [`BESIDE_FROM_WIDTH`]: the reading views' panes go over the page.
    small: bool,
    /// The pane a reader opened over the page of a small window ([`over_page`]): the window's own
    /// state, not a preference.
    over: Option<Pane>,
}

impl PanesUi {
    /// Lets go of the snapshot the Data pane's trees were built from (a document closed).
    pub(crate) fn forget_trees(&mut self) {
        self.trees = DataTrees::default();
    }
}

/// The narrowest window whose reading views have a pane beside the page; in a narrower one (a
/// phone, a small frame) the page keeps the whole width and a pane goes over it.
const BESIDE_FROM_WIDTH: f32 = 860.0;

/// The Data pane's field trees, built once per snapshot (and per hidden-objects toggle), and
/// what the search keeps of them, worked out once per search text: a keystroke filters the trees
/// built, a frame without one does no work on them (a model of 10,000 columns and measures).
#[derive(Debug, Default)]
struct DataTrees {
    /// The snapshot they were built from, and the hidden-objects toggle then.
    snap: Option<std::sync::Arc<Value>>,
    show_hidden: bool,
    /// Each table, by its name: (index in the snapshot's tables, name, tree).
    tables: Vec<(usize, String, Vec<Node>)>,
    /// The search text `shown` is for (folded), and per table shown, its index in `tables` and
    /// the nodes the search keeps (the whole tree when its name matches or nothing is searched).
    query: Option<String>,
    shown: Vec<(usize, Vec<Node>)>,
}

std::thread_local! {
    /// The Data pane's tree work: nodes built or compared with the search (the tests count it).
    static TREE_WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The rows of the tree drawn (the tests count them).
    static DRAWN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn tree_work(n: usize) {
    TREE_WORK.with(|c| c.set(c.get().saturating_add(n as u64)));
}

/// The Data pane's tree work done on this thread so far.
#[cfg(test)]
pub(crate) fn tree_work_done() -> u64 {
    TREE_WORK.with(std::cell::Cell::get)
}

/// The rows of the Data pane drawn on this thread so far.
#[cfg(test)]
pub(crate) fn rows_drawn() -> u64 {
    DRAWN.with(std::cell::Cell::get)
}

impl DataTrees {
    /// Brings the trees up to snapshot `snap` and the search `query` (folded).
    fn update(&mut self, snap: &std::sync::Arc<Value>, show_hidden: bool, query: &str) {
        let fresh = self
            .snap
            .as_ref()
            .is_some_and(|x| std::sync::Arc::ptr_eq(x, snap))
            && self.show_hidden == show_hidden;
        if !fresh {
            let measures_only = measures_only(snap.get("model"));
            let own = report_measures(snap);
            let mut tables: Vec<(usize, String, Vec<Node>)> = arr(snap.pointer("/model/tables"))
                .iter()
                .take(MAX_ITEMS)
                .enumerate()
                .map(|(i, tv)| {
                    (
                        i,
                        s(tv, "name").unwrap_or_default(),
                        table_tree(tv, &own, show_hidden, measures_only),
                    )
                })
                .collect();
            tables.sort_by_key(|x| x.1.to_lowercase());
            self.tables = tables;
            self.snap = Some(snap.clone());
            self.show_hidden = show_hidden;
            self.query = None;
        }
        if self.query.as_deref() == Some(query) {
            return;
        }
        self.shown = self
            .tables
            .iter()
            .enumerate()
            .filter_map(|(k, (_, name, tree))| {
                tree_work(1);
                if query.is_empty() || bicraft_env::letters::searched(name).contains(query) {
                    return Some((k, tree.clone()));
                }
                let kept = kept(tree, query);
                (!kept.is_empty()).then_some((k, kept))
            })
            .collect();
        self.query = Some(query.to_string());
    }
}

/// The nodes of `nodes` search `q` (folded) keeps: the fields whose name has it, the folders and
/// hierarchies whose name (or a level's) has it whole, the folders holding a match with only
/// those. Each node is compared once.
fn kept(nodes: &[Node], q: &str) -> Vec<Node> {
    let mut out = Vec::new();
    for n in nodes {
        tree_work(1);
        match n {
            Node::Folder(name, kids) => {
                if bicraft_env::letters::searched(name).contains(q) {
                    out.push(n.clone());
                } else {
                    let inner = kept(kids, q);
                    if !inner.is_empty() {
                        out.push(Node::Folder(name.clone(), inner));
                    }
                }
            }
            Node::Field(f, _) => {
                if bicraft_env::letters::searched(&f.name).contains(q) {
                    out.push(n.clone());
                }
            }
            Node::Hierarchy { .. } => {
                if n.matches(q) {
                    out.push(n.clone());
                }
            }
        }
    }
    out
}

/// A display folder of the Data pane being renamed: its table, its path (`\`-separated), the
/// name field's text, and whether the field takes the focus (once, when it opens).
#[derive(Debug, Clone, PartialEq)]
pub struct FolderEdit {
    pub table: String,
    pub path: String,
    pub text: String,
    pub focus: bool,
}

/// A model field the Data pane drags or checks.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// The field as commands write it: `Sales[Amount]`, `[Total]`.
    pub text: String,
    pub table: String,
    pub name: String,
    pub measure: bool,
    /// A number column (int64, double, decimal): summarized when it goes to a value well.
    pub numeric: bool,
    /// The column's `summarize_by` (`sum`, `none`…), when the model says.
    pub summarize: Option<String>,
    /// The column's data category (`City`, `Country`…), when the model says.
    pub category: Option<String>,
    /// The model discourages implicit measures: the column takes no total of its own.
    pub measures_only: bool,
    /// A measure kept in the report (`report_measure.add`), not in the model.
    pub of_report: bool,
}

/// The measures the report of snapshot `snap` keeps, that none of the model's hides: table, name, hidden.
pub(crate) fn report_measures(snap: &Value) -> Vec<(String, String, bool)> {
    let own = arr(snap.pointer("/report/measures"));
    if own.is_empty() {
        return Vec::new();
    }
    let of_model: std::collections::HashSet<String> = arr(snap.pointer("/model/tables"))
        .iter()
        .flat_map(|t| arr(t.get("measures")))
        .filter_map(|m| s(m, "name").map(|n| n.to_lowercase()))
        .collect();
    own.iter()
        .take(MAX_ITEMS)
        .filter_map(|m| {
            let name = s(m, "name").filter(|n| !of_model.contains(&n.to_lowercase()))?;
            let hidden = m.get("hidden").and_then(Value::as_bool) == Some(true);
            Some((s(m, "table")?, name, hidden))
        })
        .collect()
}

/// A field bound to a visual, dragged out of its well.
#[derive(Debug, Clone, PartialEq)]
pub struct Bound {
    pub page: String,
    pub visual: String,
    pub role: String,
    /// Its position inside the role.
    pub index: usize,
    /// Its text (`None`: a field commands cannot name, such as a hierarchy level: by position).
    pub field: Option<String>,
    pub label: String,
}

/// What is being dragged (egui's drag-and-drop payload).
#[derive(Debug, Clone, PartialEq)]
pub enum Drag {
    Field(Field),
    Bound(Bound),
    /// A whole hierarchy of the Data pane: bound as a hierarchy (`visual.bind_hierarchy`).
    Hierarchy(Hier),
}

/// A hierarchy dragged from the Data pane.
#[derive(Debug, Clone, PartialEq)]
pub struct Hier {
    pub table: String,
    pub name: String,
}

impl Drag {
    fn label(&self) -> &str {
        match self {
            Drag::Field(f) => &f.name,
            Drag::Bound(b) => &b.label,
            Drag::Hierarchy(h) => &h.name,
        }
    }
}

/// What a data role accepts (the snapshot's `roles[].kind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoleKind {
    Grouping,
    Measure,
    Either,
}

/// One data role of a visual: a well.
#[derive(Debug, Clone, PartialEq)]
pub struct Role {
    pub name: String,
    pub kind: RoleKind,
    pub max: Option<usize>,
    /// What a custom visual's package calls it, in the window's language.
    pub label: Option<String>,
    /// What the package says of it.
    pub description: Option<String>,
}

/// One field of a well, as the snapshot lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub role: String,
    /// `column`, `measure`, `aggregation`, `other`.
    pub kind: String,
    pub table: Option<String>,
    pub name: Option<String>,
    pub function: Option<String>,
    pub text: String,
    pub label: String,
    /// Its name for this visual only (`visual.rename_field`).
    pub display_name: Option<String>,
    /// What its value is shown as (`visual.show_value_as`): `percent_of_grand_total`…
    pub show_as: Option<String>,
    /// Its role shows the items with no data (`visual.show_items_no_data`).
    pub show_all: bool,
    /// A sparkline's place among the visual's sparklines (`visual.edit_sparkline {index}`).
    pub spark: Option<usize>,
}

/// A well's field being renamed for its visual (double click, or its menu).
#[derive(Debug, Clone, PartialEq)]
pub struct Rename {
    pub visual: String,
    pub role: String,
    /// Its position inside the role.
    pub index: usize,
    pub text: String,
    /// The box has had the focus once.
    pub focused: bool,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

pub(crate) fn arr(v: Option<&Value>) -> &[Value] {
    v.and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default()
}

/// `Table[Column]` as `visual.bind` reads it (quoted when the table name needs it).
pub fn column_text(table: &str, column: &str) -> String {
    let plain = !table.is_empty() && table.chars().all(|c| c.is_alphanumeric() || c == '_');
    let col = column.replace(']', "]]");
    if plain {
        format!("{table}[{col}]")
    } else {
        format!("'{}'[{col}]", table.replace('\'', "''"))
    }
}

/// `[Measure]`.
pub fn measure_text(name: &str) -> String {
    format!("[{}]", name.replace(']', "]]"))
}

/// The roles of a snapshot visual: the type's (`roles`: a custom visual's are those its package
/// declares), then those its fields use that the type does not list.
pub fn roles_of(v: &Value) -> Vec<Role> {
    let mut out: Vec<Role> = arr(v.get("roles"))
        .iter()
        .take(64)
        .filter_map(|r| {
            Some(Role {
                name: s(r, "name")?,
                kind: match r.get("kind").and_then(Value::as_str) {
                    Some("grouping") => RoleKind::Grouping,
                    Some("measure") => RoleKind::Measure,
                    _ => RoleKind::Either,
                },
                max: r
                    .get("max")
                    .and_then(Value::as_u64)
                    .and_then(|m| usize::try_from(m).ok()),
                label: s(r, "display_name").filter(|d| !d.trim().is_empty()),
                description: s(r, "description"),
            })
        })
        .collect();
    for it in items_of(v) {
        if !out.iter().any(|r| r.name.eq_ignore_ascii_case(&it.role)) && out.len() < 64 {
            out.push(Role {
                name: it.role.clone(),
                kind: RoleKind::Either,
                max: None,
                label: None,
                description: None,
            });
        }
    }
    out
}

/// The fields of a snapshot visual, in order.
pub fn items_of(v: &Value) -> Vec<Item> {
    arr(v.get("fields"))
        .iter()
        .take(500)
        .filter_map(|f| {
            let name = s(f, "name");
            let text = s(f, "text").unwrap_or_default();
            let label = s(f, "label")
                .filter(|l| !l.is_empty())
                .or_else(|| name.clone())
                .unwrap_or_else(|| text.clone());
            // a percentage is named as Desktop names it (`%GT Sum of Amount`), unless renamed
            let label = match show_as_prefix(f.get("show_as").and_then(Value::as_str)) {
                Some(p) if s(f, "display_name").is_none() => format!("{p} {label}"),
                _ => label,
            };
            Some(Item {
                role: s(f, "role")?,
                kind: s(f, "kind").unwrap_or_else(|| "other".into()),
                table: s(f, "table"),
                label,
                name,
                function: s(f, "function"),
                text,
                display_name: s(f, "display_name"),
                show_as: s(f, "show_as"),
                show_all: f.get("show_all").and_then(Value::as_bool).unwrap_or(false),
                spark: f
                    .pointer("/sparkline/index")
                    .and_then(Value::as_u64)
                    .and_then(|i| usize::try_from(i).ok()),
            })
        })
        .collect()
}

/// The aggregation `summarize_by` asks for a number column going to a value well (`None`: the
/// column itself).
fn summarized(f: &Field) -> Option<&'static str> {
    if f.measures_only {
        return None;
    }
    match f.summarize.as_deref().map(str::to_ascii_lowercase).as_deref() {
        Some("none") => None,
        Some("average") => Some("Avg"),
        Some("min") => Some("Min"),
        Some("max") => Some("Max"),
        Some("count") | Some("distinctcount") => Some("Count"),
        Some("sum") => Some("Sum"),
        _ if f.numeric => Some("Sum"),
        _ => None,
    }
}

/// Where a field dropped on a visual goes, as Desktop does it: a measure (or a number column,
/// summarized) to the first value role with room, a column to the first grouping role with room
/// (then, counted, to a value role). Returns (role, field text); `None` when no role has room.
/// `bound` is the visual's (role, field text) list.
pub fn default_target(roles: &[Role], bound: &[(String, String)], f: &Field) -> Option<(String, String)> {
    let count = |r: &Role| {
        bound
            .iter()
            .filter(|(x, _)| x.eq_ignore_ascii_case(&r.name))
            .count()
    };
    let room = |r: &Role| r.max.is_none_or(|m| count(r) < m);
    let fresh = |r: &Role, text: &str| {
        !bound
            .iter()
            .any(|(x, t)| x.eq_ignore_ascii_case(&r.name) && t.eq_ignore_ascii_case(text))
    };
    let agg = |function: &str| format!("{function}({})", f.text);
    let mut tries: Vec<(&Role, String)> = Vec::new();
    if f.measure {
        tries.extend(
            roles
                .iter()
                .filter(|r| r.kind != RoleKind::Grouping)
                .map(|r| (r, f.text.clone())),
        );
    } else if let Some(function) = summarized(f) {
        tries.extend(
            roles
                .iter()
                .filter(|r| r.kind != RoleKind::Grouping)
                .map(|r| (r, agg(function))),
        );
        tries.extend(
            roles
                .iter()
                .filter(|r| r.kind == RoleKind::Grouping)
                .map(|r| (r, f.text.clone())),
        );
    } else {
        tries.extend(
            roles
                .iter()
                .filter(|r| r.kind != RoleKind::Measure)
                .map(|r| (r, f.text.clone())),
        );
        tries.extend(
            roles
                .iter()
                .filter(|r| r.kind == RoleKind::Measure && !f.measures_only)
                .map(|r| (r, agg("Count"))),
        );
    }
    tries
        .into_iter()
        .find(|(r, text)| room(r) && fresh(r, text))
        .map(|(r, text)| (r.name.clone(), text))
}

/// The text a field takes in a given well (a number column in a value well is summarized).
fn text_for_role(role: &Role, f: &Field) -> String {
    if f.measure || role.kind == RoleKind::Grouping {
        return f.text.clone();
    }
    match summarized(f) {
        Some(function) => format!("{function}({})", f.text),
        None if role.kind == RoleKind::Measure => format!("Count({})", f.text),
        None => f.text.clone(),
    }
}

/// A well's caption for the visual's type, in BIcraft's words (the role name when it has none).
pub fn caption(visual_type: &str, role: &str, l: Lang) -> String {
    let bar = visual_type.to_ascii_lowercase().contains("barchart");
    let pie = matches!(visual_type, "pieChart" | "donutChart");
    let scatter = visual_type == "scatterChart";
    let chart = visual_type.to_ascii_lowercase().contains("chart") && !pie && !scatter;
    let t = match role {
        "Category" if bar => l.t("Y-axis", "Axe Y"),
        "Category" if pie => l.t("Legend", "Légende"),
        // a scatter chart's Category groups its points; X and Y are its two values
        "Category" if scatter => l.t("Details", "Détails"),
        "Category" if chart => l.t("X-axis", "Axe X"),
        "Category" => l.t("Category", "Catégorie"),
        "Group" => l.t("Category", "Catégorie"),
        "Y" if bar => l.t("X-axis", "Axe X"),
        "Y" if visual_type == "gauge" => l.t("Value", "Valeur"),
        "Y" if scatter => l.t("Y values", "Valeurs Y"),
        "Y" if chart => l.t("Y-axis", "Axe Y"),
        "X" if scatter => l.t("X values", "Valeurs X"),
        "Y2" => l.t("Secondary y-axis", "Axe Y secondaire"),
        "Series" if pie => l.t("Details", "Détails"),
        "Series" => l.t("Legend", "Légende"),
        "Rows" if visual_type == "pivotTable" => l.t("Rows", "Lignes"),
        "Rows" => l.t("Small multiples", "Multiples"),
        "Columns" => l.t("Columns", "Colonnes"),
        "Values" if visual_type == "tableEx" => l.t("Columns", "Colonnes"),
        "Values" if visual_type == "card" || visual_type == "multiRowCard" => l.t("Fields", "Champs"),
        "Values" if visual_type.to_ascii_lowercase().contains("slicer") => l.t("Field", "Champ"),
        "Values" | "Y" => l.t("Values", "Valeurs"),
        "Tooltips" => l.t("Tooltips", "Info-bulles"),
        "Details" => l.t("Details", "Détails"),
        "Size" => l.t("Size", "Taille"),
        "X" => l.t("X-axis", "Axe X"),
        "Legend" => l.t("Legend", "Légende"),
        "Target" | "TargetValue" => l.t("Target", "Cible"),
        "MinValue" => l.t("Minimum", "Minimum"),
        "MaxValue" => l.t("Maximum", "Maximum"),
        "Indicator" => l.t("Indicator", "Indicateur"),
        "TrendLine" => l.t("Trend line", "Courbe de tendance"),
        "Goal" => l.t("Goal", "Objectif"),
        "Play" => l.t("Play axis", "Axe de lecture"),
        "Breakdown" => l.t("Breakdown", "Décomposition"),
        "Analyze" => l.t("Analyze", "Analyser"),
        "ExplainBy" => l.t("Explain by", "Expliquer par"),
        "Value" => l.t("Value", "Valeur"),
        "PathID" => l.t("Path ID", "ID du chemin"),
        "PointOrder" => l.t("Point order", "Ordre des points"),
        "Label" => l.t("Label", "Étiquette"),
        "Data" => l.t("Data", "Données"),
        "parameterValues" => l.t("Parameter values", "Valeurs de paramètre"),
        _ => return role.to_string(),
    };
    t.to_string()
}

/// What pointing at a well's caption says: the role's name; for a custom visual's, what its package
/// says of it, what it takes and how many.
fn well_tip(role: &Role, l: Lang) -> String {
    if role.label.is_none() {
        return role.name.clone();
    }
    let mut lines = Vec::new();
    lines.extend(role.description.clone());
    lines.push(
        match role.kind {
            RoleKind::Grouping => l.t("Takes columns", "Prend des colonnes"),
            RoleKind::Measure => l.t(
                "Takes measures and summarized columns",
                "Prend des mesures et des colonnes agrégées",
            ),
            RoleKind::Either => l.t("Takes columns and measures", "Prend des colonnes et des mesures"),
        }
        .to_string(),
    );
    if let Some(n) = role.max {
        lines.push(crate::trn!(
            l,
            n,
            ["{n} field at most", "{n} fields at most"],
            ["{n} champ au plus", "{n} champs au plus"]
        ));
    }
    lines.push(role.name.clone());
    lines.join("\n")
}

/// "Show value as" choices: (code for `visual.show_value_as`, EN, FR, matrix only).
const SHOW_VALUE_AS: &[(&str, &str, &str, bool)] = &[
    ("none", "No calculation", "Aucun calcul", false),
    (
        "percent_of_grand_total",
        "Percent of grand total",
        "Pourcentage du total général",
        false,
    ),
    (
        "percent_of_column_total",
        "Percent of column total",
        "Pourcentage du total de la colonne",
        true,
    ),
    (
        "percent_of_row_total",
        "Percent of row total",
        "Pourcentage du total de la ligne",
        true,
    ),
];

/// The prefix a well shows before a field shown as a percentage (Desktop's `%GT`, `%CT`, `%RT`).
fn show_as_prefix(code: Option<&str>) -> Option<&'static str> {
    match code? {
        "percent_of_grand_total" => Some("%GT"),
        "percent_of_column_total" => Some("%CT"),
        "percent_of_row_total" => Some("%RT"),
        _ => None,
    }
}

/// The aggregations a well's column offers: (code for `visual.set_aggregation`, EN, FR, numbers
/// only).
const AGGREGATIONS: &[(&str, &str, &str, bool)] = &[
    ("none", "Don't summarize", "Ne pas synthétiser", false),
    ("Sum", "Sum", "Somme", true),
    ("Avg", "Average", "Moyenne", true),
    ("Min", "Minimum", "Minimum", false),
    ("Max", "Maximum", "Maximum", false),
    ("Count", "Count (distinct)", "Nombre (distincts)", false),
    ("CountNonNull", "Count (not blank)", "Nombre (non vides)", false),
    ("Median", "Median", "Médiane", true),
    ("StandardDeviation", "Standard deviation", "Écart type", true),
    ("Variance", "Variance", "Variance", true),
];

fn aggregation_text(code: Option<&str>, l: Lang) -> &'static str {
    let code = code.unwrap_or("none");
    AGGREGATIONS
        .iter()
        .find(|a| a.0.eq_ignore_ascii_case(code))
        .map_or("", |a| l.t(a.1, a.2))
}

/// Runs command `id` on the active document, as a pane's action: refused with the reason in the
/// status bar when the session cannot run it.
pub(crate) fn exec(app: &mut App, id: &'static str, params: Value) -> bool {
    if let Err(why) = ribbon::state(app, id) {
        app.status = crate::tr!(app.lang, "Unavailable: {why}", "Indisponible : {why}", why);
        return false;
    }
    app.run(Call { id, params }, Then::Nothing)
}

/// The selected visual's snapshot entry.
fn selected(app: &App) -> Option<(VisualSel, Held)> {
    let sel = app.cmd.visual.clone()?;
    let v = held(app, &sel)?;
    Some((sel, v))
}

/// A visual's entry of the snapshot, held while the app changes: the snapshot is shared, not the
/// entry (up to 1,000 rows of data) copied at every frame.
struct Held {
    snap: std::sync::Arc<Value>,
    page: usize,
    visual: usize,
}

impl std::ops::Deref for Held {
    type Target = Value;
    fn deref(&self) -> &Value {
        arr(self.snap.pointer("/report/pages"))
            .get(self.page)
            .and_then(|p| arr(p.get("visuals")).get(self.visual))
            .unwrap_or(&Value::Null)
    }
}

fn held(app: &App, sel: &VisualSel) -> Option<Held> {
    let snap = &app.loaded.as_ref()?.snap;
    let named = |list: &[Value], name: &str| {
        list.iter()
            .position(|v| v.get("name").and_then(Value::as_str) == Some(name))
    };
    let pages = arr(snap.pointer("/report/pages"));
    let page = named(pages, &sel.page)?;
    let visual = named(arr(pages.get(page)?.get("visuals")), &sel.visual)?;
    Some(Held {
        snap: std::sync::Arc::clone(snap),
        page,
        visual,
    })
}

fn visual_value(app: &App, sel: &VisualSel) -> Option<Value> {
    held(app, sel).map(|v| Value::clone(&v))
}

/// Whether model field `f` is bound to visual `v` (any role).
fn is_bound(v: &Value, f: &Field) -> Vec<(String, Option<String>, usize)> {
    let mut per_role: Vec<(String, usize)> = Vec::new();
    let mut out = Vec::new();
    for it in items_of(v) {
        let pos = match per_role
            .iter_mut()
            .find(|(r, _)| r.eq_ignore_ascii_case(&it.role))
        {
            Some((_, n)) => {
                *n += 1;
                *n - 1
            }
            None => {
                per_role.push((it.role.clone(), 1));
                0
            }
        };
        let same_name = it
            .name
            .as_deref()
            .is_some_and(|n| n.eq_ignore_ascii_case(&f.name));
        let same_table = it
            .table
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case(&f.table));
        let hit = match it.kind.as_str() {
            "measure" => f.measure && same_name,
            "column" | "aggregation" => !f.measure && same_name && same_table,
            _ => false,
        };
        if hit {
            out.push((it.role.clone(), Some(it.text.clone()), pos));
        }
    }
    out
}

/// Binds `f` to visual `sel` (whose snapshot entry is `v`) in its default role; says why in the
/// status bar when no role has room. In a visual of one well (a card), it takes the place of the field there.
fn bind_default(app: &mut App, sel: &VisualSel, v: &Value, f: &Field) {
    let roles = roles_of(v);
    let bound: Vec<(String, String)> = items_of(v).into_iter().map(|i| (i.role, i.text)).collect();
    let target = default_target(&roles, &bound, f).or_else(|| match roles.as_slice() {
        [_] => default_target(&roles, &[], f).filter(|t| !bound.contains(t)),
        _ => None,
    });
    match target {
        Some((role, text)) => {
            exec(
                app,
                "visual.bind",
                json!({"page": sel.page, "visual": sel.visual, "role": role, "field": text, "replace": true}),
            );
        }
        None if f.measures_only && !f.measure && roles.iter().any(|r| r.kind == RoleKind::Measure) => {
            app.status = no_implicit(app.lang).to_string();
        }
        None => {
            app.status = app
                .lang
                .t(
                    "This visual has no room for that field: take one of its fields out first (the × beside it).",
                    "Ce visuel n'a pas de place pour ce champ : retirez d'abord l'un de ses champs (la × à côté de lui).",
                )
                .to_string();
        }
    }
}

/// Why a column takes no total in a model that discourages implicit measures.
fn no_implicit(l: Lang) -> &'static str {
    l.t(
        "This model discourages implicit measures: create a measure for the total of this column.",
        "Ce modèle déconseille les mesures implicites : créez une mesure pour le total de cette colonne.",
    )
}

/// The pointer's position this frame.
fn pointer(ui: &Ui) -> Option<egui::Pos2> {
    ui.input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos()))
}

fn released(ui: &Ui) -> bool {
    ui.input(|i| i.pointer.any_released())
}

/// The payload being dragged, if it is the panes'.
fn dragging(ctx: &egui::Context) -> Option<Drag> {
    DragAndDrop::payload::<Drag>(ctx).map(|d| (*d).clone())
}

/// Draws the panes (Report view): the rail of the closed ones at the right edge, then Selection,
/// Bookmarks, Sync slicers, Data, Build and Filters, from the edge inwards. Called before the
/// canvas.
pub fn show(app: &mut App, ui: &mut Ui) {
    let t = Tokens::of(app.prefs.theme);
    let frame = pane_frame(&t);
    let strip = egui::Frame::NONE
        .fill(t.chrome)
        .inner_margin(egui::Margin::symmetric(3, 8));
    let l = app.lang;
    let window = ui.ctx().content_rect().width();
    app.panes.narrow = window < FILTERS_FROM_WIDTH;
    // (a phone on its side has no height for a pane beside its page either)
    app.panes.small = window < BESIDE_FROM_WIDTH || crate::phone::reads(app, ui.ctx());
    if over_page(app) {
        pane_over(app, ui, frame);
        return;
    }
    app.panes.over = None;
    fit(app, ui.available_width());
    // The right rail: one icon per closed pane, at the window's edge (a click opens it), and per
    // open pane the window has no room for (a click shows it in the place of another). One
    // rail keeps the canvas wide whatever the number of panes closed, as Desktop's right rail.
    if RAIL.iter().any(|(pane, _)| on_rail(app, *pane)) {
        let r = egui::Panel::right("bicraft-panes-rail")
            .exact_size(STRIP_W)
            .resizable(false)
            .frame(strip)
            .show(ui, |ui| {
                for (pane, icon) in RAIL {
                    if !on_rail(app, pane) {
                        continue;
                    }
                    let tip = rail_tip(l, pane);
                    // by its pane, not its place: the next icon takes the place of the one used
                    let icon = ui
                        .push_id(tip, |ui| widgets::icon_toggle(ui, icon, tip, true, false))
                        .inner;
                    if let Some(region) = region(pane) {
                        keyboard::rail_icon(app, region, &icon);
                    }
                    if icon.clicked() {
                        open_pane(app, pane);
                    }
                }
            });
        keyboard::pane(app, ui, keyboard::Region::Rail, r.response.rect);
    }
    // Selection (rightmost of the panes, as in Desktop)
    if shown(app, Pane::Selection) {
        let r = panel(app, Pane::Selection, "bicraft-selection-pane")
            .frame(frame)
            .show(ui, |ui| crate::selection_pane::show(app, ui));
        keep_width(app, ui, r.response.rect.width(), Pane::Selection);
        keyboard::section(app, ui, keyboard::Section::Selection, r.response.rect);
    }
    // Bookmarks (left of the Selection pane)
    if shown(app, Pane::Bookmarks) {
        let r = panel(app, Pane::Bookmarks, "bicraft-bookmarks-pane")
            .frame(frame)
            .show(ui, |ui| crate::bookmarks_pane::show(app, ui));
        keep_width(app, ui, r.response.rect.width(), Pane::Bookmarks);
        keyboard::pane(app, ui, keyboard::Region::Bookmarks, r.response.rect);
    }
    // Sync slicers (left of the Bookmarks pane)
    if shown(app, Pane::Sync) {
        let r = panel(app, Pane::Sync, "bicraft-sync-pane")
            .frame(frame)
            .show(ui, |ui| crate::sync_pane::show(app, ui));
        keep_width(app, ui, r.response.rect.width(), Pane::Sync);
        keyboard::pane(app, ui, keyboard::Region::Sync, r.response.rect);
    }
    // Data (the Page visuals pane while the mobile layout is edited, crate::mobile)
    if shown(app, Pane::Data) {
        let r = panel(app, Pane::Data, "bicraft-data-pane")
            .frame(frame)
            .show(ui, |ui| {
                if crate::mobile::editing(app) {
                    crate::mobile::pane(app, ui);
                } else {
                    data_pane(app, ui);
                }
            });
        keep_width(app, ui, r.response.rect.width(), Pane::Data);
        keyboard::pane(app, ui, keyboard::Region::Data, r.response.rect);
    }
    // Build
    if shown(app, Pane::Build) {
        let r = panel(app, Pane::Build, "bicraft-build-pane")
            .frame(frame)
            .show(ui, |ui| build_pane(app, ui));
        keep_width(app, ui, r.response.rect.width(), Pane::Build);
        keyboard::pane(app, ui, keyboard::Region::Build, r.response.rect);
    }
    // Filters (left of Build, as in Desktop)
    if shown(app, Pane::Filters) {
        let r = panel(app, Pane::Filters, "bicraft-filters-pane")
            .frame(crate::filter_pane_ui::frame(app, frame))
            .show(ui, |ui| crate::filters_pane::pane(app, ui));
        crate::filter_pane_ui::paint_border(app, ui, r.response.rect);
        keep_width(app, ui, r.response.rect.width(), Pane::Filters);
        keyboard::pane(app, ui, keyboard::Region::Filters, r.response.rect);
    }
    // the Performance analyzer, when it is open (left of the others; not in the reading views)
    if !app.chrome.reading() {
        let widest = widest(app, Pane::Perf);
        let w = crate::perf_pane::show(app, ui, frame, widest);
        app.panes.perf_width = w.or(app.panes.perf_width);
        // the Problems pane, when it is open (left of the Performance analyzer)
        let widest = self::widest(app, Pane::Problems);
        let w = crate::problems_pane::show(app, ui, frame, widest, "bicraft-problems-pane");
        app.panes.problems_width = w.or(app.panes.problems_width);
    }
}

/// Whether the panes go over the page, one at a time and only when asked for: a reading view in a
/// small window.
pub(crate) fn over_page(app: &App) -> bool {
    app.chrome.reading() && app.panes.small
}

/// The pane a reader opened over the page, at its right edge; Escape closes it, as its title's
/// button and the toolbar's do.
fn pane_over(app: &mut App, ui: &mut Ui, frame: egui::Frame) {
    let Some(pane) = app.panes.over.filter(|p| offered(app, *p)) else {
        return;
    };
    let ctx = ui.ctx().clone();
    // Escape closes what is over the pane first: a dialog, a list, the text being typed
    let area = egui::Id::unique("bicraft-pane-over");
    if !app.keyboard.covered(area)
        && !keyboard::text_had_focus(app, &ctx)
        && app.popup.is_none()
        && keyboard::escape(&ctx)
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        close_pane(app, pane);
        return;
    }
    let room = ui.available_rect_before_wrap();
    // a strip of the page stays in sight beside it, but in a window as narrow as a phone
    let phone = crate::phone::reads(app, &ctx);
    let w = if crate::phone::narrow(&ctx) {
        room.width()
    } else {
        pane_width(app, pane).min(room.width() - STRIP_W)
    };
    let rect = egui::Rect::from_min_max(egui::pos2(room.max.x - w, room.min.y), room.max);
    if !rect.is_positive() {
        return;
    }
    egui::Area::new(area)
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .constrain(false)
        .show(&ctx, |ui| {
            // the page under it takes no click
            ui.allocate_rect(rect, egui::Sense::hover());
            let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect));
            if phone {
                crate::phone::thumbs(&mut ui);
            }
            let panel = egui::Panel::right("bicraft-pane-over")
                .resizable(false)
                .exact_size(w);
            if pane == Pane::Filters {
                panel
                    .frame(crate::filter_pane_ui::frame(app, frame))
                    .show(&mut ui, |ui| crate::filters_pane::pane(app, ui));
                crate::filter_pane_ui::paint_border(app, &ui, rect);
                keyboard::pane(app, &ui, keyboard::Region::Filters, rect);
            } else {
                panel
                    .frame(frame)
                    .show(&mut ui, |ui| crate::bookmarks_pane::show(app, ui));
                keyboard::pane(app, &ui, keyboard::Region::Bookmarks, rect);
            }
        });
}

/// Closes the Filters or the Bookmarks pane, and keeps the change (not a small window's pane over
/// the page, which opens only when asked for).
pub(crate) fn close_pane(app: &mut App, pane: Pane) {
    if over_page(app) {
        app.panes.over = None;
        return;
    }
    match pane {
        Pane::Filters => app.prefs.panes.choose_filters(false),
        Pane::Bookmarks => app.prefs.panes.bookmarks = false,
        _ => return,
    }
    app.save_prefs();
}

fn pane_frame(t: &Tokens) -> egui::Frame {
    egui::Frame::NONE
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.card_border))
        .inner_margin(egui::Margin::same(10))
}

/// The Problems pane outside the Report view: the status bar has its button in every view, so
/// every view has the pane. Called before the main view, where [`show`] is not.
pub(crate) fn show_problems(app: &mut App, ui: &mut Ui) {
    if !app.has_doc() {
        return;
    }
    // nothing waits on the rail here: [`fit`] shares the room again back in the Report view
    app.panes.folded.clear();
    let frame = pane_frame(&Tokens::of(app.prefs.theme));
    // the Model view has panes of its own: a quarter of the window leaves its diagram room
    let widest = (ui.available_width() * 0.25).clamp(*PANE_WIDTHS.start(), *PANE_WIDTHS.end());
    // a name of its own, so the width it has in the Report view comes back there
    crate::problems_pane::show(app, ui, frame, widest, "bicraft-problems-pane-alone");
}

/// The panes in the order they keep their place when several opened at once (the window's first
/// frame): those closed until asked for, then Build and Data; the Filters pane folds first.
const PLACES: [Pane; 8] = [
    Pane::Problems,
    Pane::Perf,
    Pane::Selection,
    Pane::Bookmarks,
    Pane::Sync,
    Pane::Build,
    Pane::Data,
    Pane::Filters,
];

/// Shares the room `width` (what the view rail leaves) between the page and the panes open: the
/// panes last asked for keep their width while the page keeps its share ([`PAGE_SHARE`]), the
/// others wait on the rail. Nothing is written to the preferences: a wider window shows them all
/// again.
fn fit(app: &mut App, width: f32) {
    let mut recent: Vec<Pane> = PLACES
        .into_iter()
        .filter(|p| pane_open(app, *p) && !app.panes.recent.contains(p))
        .collect();
    recent.extend(app.panes.recent.iter().copied().filter(|p| pane_open(app, *p)));
    let mut spare = (width - STRIP_W).max(0.0) * (1.0 - PAGE_SHARE);
    let mut folded = Vec::new();
    let mut first = true;
    for p in recent.iter().copied().filter(|p| offered(app, *p)) {
        let w = pane_width(app, p);
        if first || w <= spare {
            spare -= w;
        } else {
            folded.push(p);
        }
        first = false;
    }
    app.panes.recent = recent;
    app.panes.folded = folded;
    app.panes.spare = spare;
}

/// Whether `pane` is drawn: open, offered, and with room for it.
pub(crate) fn shown(app: &App, pane: Pane) -> bool {
    if over_page(app) {
        return app.panes.over == Some(pane) && offered(app, pane);
    }
    pane_open(app, pane) && offered(app, pane) && !folded(app, pane)
}

/// Whether `pane` is open and waits on the rail for a wider window.
pub(crate) fn folded(app: &App, pane: Pane) -> bool {
    app.tab == crate::app::Tab::Report && app.panes.folded.contains(&pane)
}

/// Whether the rail has `pane`'s icon. The Performance analyzer and the Problems pane open from
/// the ribbon and the status bar: theirs is there only while they are folded.
fn on_rail(app: &App, pane: Pane) -> bool {
    match pane {
        Pane::Perf | Pane::Problems => offered(app, pane) && folded(app, pane),
        _ => offered(app, pane) && !shown(app, pane),
    }
}

/// The width the page shown gives its Filters pane (`page.format_filter_pane {width}`).
fn page_filters_width(app: &App) -> Option<f32> {
    crate::filter_pane_ui::active_style(app).pane.width
}

/// The width `pane` was given.
fn pane_width(app: &App, pane: Pane) -> f32 {
    let p = &app.prefs.panes;
    match pane {
        Pane::Data => p.data_width,
        Pane::Build => p.build_width,
        Pane::Filters => match (page_filters_width(app), app.panes.filters_dragged) {
            (Some(page), Some((from, to))) if from == page => to,
            (Some(page), _) => page,
            (None, _) => p.filters_width,
        },
        Pane::Selection => p.selection_width,
        Pane::Bookmarks => p.bookmarks_width,
        Pane::Sync => p.sync_width,
        Pane::Perf => app.panes.perf_width.unwrap_or(crate::perf_pane::WIDTH),
        Pane::Problems => app.panes.problems_width.unwrap_or(crate::problems_pane::WIDTH),
    }
}

/// The widest `pane` may be drawn or dragged: its width and what the page can spare.
fn widest(app: &App, pane: Pane) -> f32 {
    (pane_width(app, pane) + app.panes.spare)
        .min(*PANE_WIDTHS.end())
        .max(*PANE_WIDTHS.start())
}

/// The egui panel of `pane`. A pane wider than its place is drawn narrower under a name of its
/// own, so the width the person gave it comes back with the room.
fn panel(app: &App, pane: Pane, name: &'static str) -> egui::Panel {
    let (w, max) = (pane_width(app, pane), widest(app, pane));
    if w > max {
        egui::Panel::right((name, "narrow"))
            .resizable(false)
            .exact_size(max)
    } else {
        // egui keeps the width of a panel by its name: a page's own width has one of its own
        let own = page_filters_width(app).filter(|_| pane == Pane::Filters);
        let panel = match own {
            Some(w) => egui::Panel::right((name, "page", w.to_bits())),
            None => egui::Panel::right(name),
        };
        panel
            .resizable(true)
            .default_size(w)
            .size_range(*PANE_WIDTHS.start()..=max)
    }
}

/// The right rail's icons, in the order listed: each opens its pane.
const RAIL: [(Pane, Icon); 8] = [
    (Pane::Selection, Icon::Layers),
    (Pane::Bookmarks, Icon::Pin),
    (Pane::Sync, Icon::Link),
    (Pane::Data, Icon::Table),
    (Pane::Build, Icon::Chart),
    (Pane::Filters, Icon::Filter),
    (Pane::Perf, Icon::Play),
    (Pane::Problems, Icon::Warning),
];

/// Whether `pane` is open. The Filters pane starts closed in a narrow window until the person
/// opens it; in the reading views, on a page without a filter until the reader asks for it.
fn pane_open(app: &App, pane: Pane) -> bool {
    match pane {
        Pane::Data => app.prefs.panes.data,
        Pane::Build => app.prefs.panes.build,
        Pane::Filters => {
            app.prefs.panes.filters
                && (app.prefs.panes.filters_chosen || !app.panes.narrow)
                && (!app.chrome.reading()
                    || app.panes.filters_asked
                    || crate::filters_pane::page_has_filters(app))
        }
        Pane::Selection => app.prefs.panes.selection,
        Pane::Bookmarks => app.prefs.panes.bookmarks,
        Pane::Sync => app.prefs.panes.sync,
        Pane::Perf => app.cmd.perf.open,
        Pane::Problems => app.cmd.problems.open,
    }
}

/// Whether `pane` is offered at all: the report hides the Filters pane from its readers
/// (`report.settings {filter_pane_visible: false}`, the pane's eye), and the reading views offer
/// only the Filters and Bookmarks panes ([`crate::reading`]).
fn offered(app: &App, pane: Pane) -> bool {
    match pane {
        Pane::Filters => !crate::filters_pane::hidden_from_reader(app),
        Pane::Bookmarks => true,
        Pane::Selection | Pane::Sync | Pane::Data | Pane::Build | Pane::Perf | Pane::Problems => {
            !app.chrome.reading()
        }
    }
}

/// Whether the Filters pane is offered to this window ([`offered`]).
pub fn filters_offered(app: &App) -> bool {
    offered(app, Pane::Filters)
}

/// Opens `pane` (or shows it again, when the window had no room for it), and keeps the change.
pub(crate) fn open_pane(app: &mut App, pane: Pane) {
    if over_page(app) {
        app.panes.over = Some(pane);
        return;
    }
    raise(app, pane);
    match pane {
        Pane::Data => app.prefs.panes.data = true,
        Pane::Build => app.prefs.panes.build = true,
        Pane::Filters => {
            app.prefs.panes.choose_filters(true);
            app.panes.filters_asked = true;
        }
        Pane::Selection => app.prefs.panes.selection = true,
        Pane::Bookmarks => app.prefs.panes.bookmarks = true,
        Pane::Sync => app.prefs.panes.sync = true,
        Pane::Perf => app.cmd.perf.open = true,
        Pane::Problems => app.cmd.problems.open = true,
    }
    app.save_prefs();
}

/// Opens `pane` in the Report view, or closes it when it is shown, and keeps the change.
pub(crate) fn toggle(app: &mut App, pane: Pane) {
    if app.tab != crate::app::Tab::Report {
        app.show_tab(crate::app::Tab::Report);
        open_pane(app, pane);
    } else if !shown(app, pane) {
        open_pane(app, pane);
    } else {
        match pane {
            Pane::Data => app.prefs.panes.data = false,
            Pane::Build => app.prefs.panes.build = false,
            Pane::Filters => app.prefs.panes.filters = false,
            Pane::Selection => app.prefs.panes.selection = false,
            Pane::Bookmarks => app.prefs.panes.bookmarks = false,
            Pane::Sync => app.prefs.panes.sync = false,
            Pane::Perf => app.cmd.perf.open = false,
            Pane::Problems => app.cmd.problems.open = false,
        }
        app.save_prefs();
        return;
    }
    if pane == Pane::Perf {
        crate::perf_pane::fetch(app);
    }
}

/// View › Show panes: the five panes a report's author opens and closes.
pub(crate) fn toggles(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let report = app.tab == crate::app::Tab::Report;
    let panes = [
        (Pane::Filters, Icon::Filter, l.t("Filters", "Filtres")),
        (Pane::Bookmarks, Icon::Pin, l.t("Bookmarks", "Signets")),
        (Pane::Selection, Icon::Layers, l.t("Selection", "Sélection")),
        (
            Pane::Perf,
            Icon::Play,
            l.t("Performance analyzer", "Analyseur de performances"),
        ),
        (
            Pane::Sync,
            Icon::Link,
            l.t("Sync slicers", "Synchroniser les segments"),
        ),
    ];
    for column in panes.chunks(3) {
        widgets::rows(ui, |ui| {
            for (pane, icon, label) in column {
                let on = report && shown(app, *pane);
                let can = offered(app, *pane);
                let r = widgets::small_button(ui, *icon, label, can, on);
                widgets::switches(&r, on);
                let r = r
                    .on_hover_text(l.t("Show or hide the pane", "Afficher ou masquer le volet"))
                    .why(
                        can,
                        l.t(
                            "The report hides this pane from its readers.",
                            "Le rapport masque ce volet à ses lecteurs.",
                        ),
                    );
                if r.clicked() {
                    toggle(app, *pane);
                }
            }
        });
    }
}

/// Gives `pane` its place before the other panes open.
pub(crate) fn raise(app: &mut App, pane: Pane) {
    app.panes.recent.retain(|p| *p != pane);
    app.panes.recent.insert(0, pane);
}

/// `pane` as the keyboard names it, when the rail opens it.
fn region(pane: Pane) -> Option<keyboard::Region> {
    use keyboard::Region;
    match pane {
        Pane::Data => Some(Region::Data),
        Pane::Build => Some(Region::Build),
        Pane::Filters => Some(Region::Filters),
        Pane::Selection => Some(Region::Selection),
        Pane::Bookmarks => Some(Region::Bookmarks),
        Pane::Sync => Some(Region::Sync),
        // opened from the ribbon and the status bar
        Pane::Perf | Pane::Problems => None,
    }
}

/// The rail icon's tip: the pane it opens.
fn rail_tip(l: crate::i18n::Lang, pane: Pane) -> &'static str {
    match pane {
        Pane::Selection => l.t("Open the Selection pane", "Ouvrir le volet Sélection"),
        Pane::Bookmarks => l.t("Open the Bookmarks pane", "Ouvrir le volet Signets"),
        Pane::Sync => l.t(
            "Open the Sync slicers pane",
            "Ouvrir le volet Synchroniser les segments",
        ),
        Pane::Data => l.t("Open the Data pane", "Ouvrir le volet Données"),
        Pane::Build => l.t("Open the Visualizations pane", "Ouvrir le volet Visualisations"),
        Pane::Filters => l.t("Open the Filters pane", "Ouvrir le volet Filtres"),
        Pane::Perf => l.t(
            "Open the Performance analyzer",
            "Ouvrir l'Analyseur de performances",
        ),
        Pane::Problems => l.t("Open the Problems pane", "Ouvrir le volet Problèmes"),
    }
}

/// The right panes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pane {
    Data,
    Build,
    Filters,
    Selection,
    Bookmarks,
    Sync,
    Perf,
    Problems,
}

/// Keeps a pane's width in the prefs once the person stops resizing it (not the width of a pane
/// drawn narrower for want of room).
fn keep_width(app: &mut App, ui: &Ui, w: f32, pane: Pane) {
    if !w.is_finite() || app.panes.spare < 0.0 || ui.input(|i| i.pointer.any_down()) {
        return;
    }
    let w = crate::prefs::pane_width(w).round();
    if pane == Pane::Filters
        && let Some(page) = page_filters_width(app)
    {
        // the page's width is the report's: a drag is not the person's own preference
        if (pane_width(app, pane) - w).abs() >= 1.0 {
            app.panes.filters_dragged = Some((page, w));
        }
        return;
    }
    let kept = match pane {
        Pane::Data => &mut app.prefs.panes.data_width,
        Pane::Build => &mut app.prefs.panes.build_width,
        Pane::Filters => &mut app.prefs.panes.filters_width,
        Pane::Selection => &mut app.prefs.panes.selection_width,
        Pane::Bookmarks => &mut app.prefs.panes.bookmarks_width,
        Pane::Sync => &mut app.prefs.panes.sync_width,
        // theirs is not kept
        Pane::Perf | Pane::Problems => return,
    };
    if (*kept - w).abs() >= 1.0 {
        *kept = w;
        app.save_prefs();
    }
}

/// What a pane's title leaves to the collapse button.
const TITLE_BUTTON: f32 = 30.0;

/// A pane's title row: the title (16 semibold) and the collapse button. True when clicked.
pub(crate) fn title_row(ui: &mut Ui, title: &str, collapse_tip: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    let mut collapse = false;
    ui.horizontal(|ui| {
        // a long title goes to a second line, not under the button
        ui.scope(|ui| {
            ui.set_max_width((ui.available_width() - TITLE_BUTTON).max(0.0));
            let title = egui::RichText::new(title).font(theme::bold(14.0)).color(t.text);
            ui.add(egui::Label::new(title).wrap());
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // (a sheet over a phone's screen closes, a pane at the side of the page folds)
            let mark = if widgets::thumb(ui) {
                Icon::Close
            } else {
                Icon::ChevronRight
            };
            collapse = widgets::icon_toggle(ui, mark, collapse_tip, true, false).clicked();
        });
    });
    ui.add_space(4.0);
    collapse
}

// ----- Data pane -----

/// One node of a table's field tree.
#[derive(Debug, Clone)]
enum Node {
    Folder(String, Vec<Node>),
    Field(Field, bool),
    Hierarchy {
        name: String,
        hidden: bool,
        levels: Vec<Field>,
    },
}

impl Node {
    fn sort_key(&self) -> (u8, String) {
        match self {
            Node::Folder(n, _) => (0, n.to_lowercase()),
            Node::Hierarchy { name, .. } => (1, name.to_lowercase()),
            Node::Field(f, _) => (1, f.name.to_lowercase()),
        }
    }

    fn matches(&self, q: &str) -> bool {
        match self {
            Node::Folder(n, kids) => {
                bicraft_env::letters::searched(n).contains(q) || kids.iter().any(|k| k.matches(q))
            }
            Node::Field(f, _) => bicraft_env::letters::searched(&f.name).contains(q),
            Node::Hierarchy { name, levels, .. } => {
                bicraft_env::letters::searched(name).contains(q)
                    || levels
                        .iter()
                        .any(|f| bicraft_env::letters::searched(&f.name).contains(q))
            }
        }
    }
}

/// The levels of display folder `folder` (`\` or `/` separated), as the tree nests them.
pub(crate) fn folder_parts(folder: Option<&str>) -> Vec<&str> {
    folder
        .unwrap_or("")
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .take(8)
        .collect()
}

/// Puts `node` under display folder `folder` (`\`-separated levels) of `nodes`.
fn place(nodes: &mut Vec<Node>, folder: Option<&str>, node: Node) {
    let parts = folder_parts(folder);
    let mut at = nodes;
    for p in parts {
        let i = match at.iter().position(|n| matches!(n, Node::Folder(f, _) if f == p)) {
            Some(i) => i,
            None => {
                at.push(Node::Folder(p.to_string(), Vec::new()));
                at.len() - 1
            }
        };
        let Some(Node::Folder(_, kids)) = at.get_mut(i) else {
            return;
        };
        at = kids;
    }
    at.push(node);
}

fn sort_nodes(nodes: &mut [Node]) {
    nodes.sort_by_key(Node::sort_key);
    for n in nodes {
        if let Node::Folder(_, kids) = n {
            sort_nodes(kids);
        }
    }
}

/// Whether snapshot model `model` discourages implicit measures: its columns' totals are asked of measures.
fn measures_only(model: Option<&Value>) -> bool {
    model.and_then(|m| m.get("discourage_implicit_measures")) == Some(&Value::Bool(true))
}

/// A snapshot table's field tree, with those of the measures of the report (`own`) that are on it (hidden objects only with
/// `show_hidden`; `measures_only`: [`measures_only`]).
fn table_tree(
    t: &Value,
    own: &[(String, String, bool)],
    show_hidden: bool,
    measures_only: bool,
) -> Vec<Node> {
    let table = s(t, "name").unwrap_or_default();
    let mut nodes = Vec::new();
    let hidden = |v: &Value| v.get("hidden").and_then(Value::as_bool) == Some(true);
    let numeric = |dt: Option<&str>| matches!(dt, Some("int64" | "double" | "decimal"));
    for c in arr(t.get("columns")).iter().take(MAX_ITEMS) {
        tree_work(1);
        let Some(name) = s(c, "name") else { continue };
        if hidden(c) && !show_hidden {
            continue;
        }
        let f = Field {
            text: column_text(&table, &name),
            table: table.clone(),
            name,
            measure: false,
            numeric: numeric(c.get("data_type").and_then(Value::as_str)),
            summarize: s(c, "summarize_by"),
            category: s(c, "data_category"),
            measures_only,
            of_report: false,
        };
        place(
            &mut nodes,
            c.get("display_folder").and_then(Value::as_str),
            Node::Field(f, hidden(c)),
        );
    }
    for m in arr(t.get("measures")).iter().take(MAX_ITEMS) {
        tree_work(1);
        let Some(name) = s(m, "name") else { continue };
        if hidden(m) && !show_hidden {
            continue;
        }
        let f = Field {
            text: measure_text(&name),
            table: table.clone(),
            name,
            measure: true,
            numeric: true,
            summarize: None,
            category: None,
            measures_only,
            of_report: false,
        };
        place(
            &mut nodes,
            m.get("display_folder").and_then(Value::as_str),
            Node::Field(f, hidden(m)),
        );
    }
    for (_, name, hidden) in own.iter().filter(|(t, ..)| t.eq_ignore_ascii_case(&table)) {
        if *hidden && !show_hidden {
            continue;
        }
        tree_work(1);
        let f = Field {
            text: measure_text(name),
            table: table.clone(),
            name: name.clone(),
            measure: true,
            numeric: true,
            summarize: None,
            category: None,
            measures_only,
            of_report: true,
        };
        nodes.push(Node::Field(f, *hidden));
    }
    let col_info = |name: &str| {
        arr(t.get("columns"))
            .iter()
            .find(|c| c.get("name").and_then(Value::as_str) == Some(name))
            .cloned()
    };
    for h in arr(t.get("hierarchy_levels")).iter().take(MAX_ITEMS) {
        let Some(name) = s(h, "name") else { continue };
        if hidden(h) && !show_hidden {
            continue;
        }
        let levels = arr(h.get("levels"))
            .iter()
            .filter_map(|lv| {
                let column = s(lv, "column")?;
                let info = col_info(&column);
                Some(Field {
                    text: column_text(&table, &column),
                    table: table.clone(),
                    name: s(lv, "name").unwrap_or_else(|| column.clone()),
                    measure: false,
                    numeric: numeric(
                        info.as_ref()
                            .and_then(|c| c.get("data_type"))
                            .and_then(Value::as_str),
                    ),
                    summarize: info.as_ref().and_then(|c| s(c, "summarize_by")),
                    category: info.as_ref().and_then(|c| s(c, "data_category")),
                    measures_only,
                    of_report: false,
                })
            })
            .collect();
        place(
            &mut nodes,
            h.get("display_folder").and_then(Value::as_str),
            Node::Hierarchy {
                name,
                hidden: hidden(h),
                levels,
            },
        );
    }
    sort_nodes(&mut nodes);
    nodes
}

/// The state the Data pane's rows need, computed once per frame.
struct DataCx {
    /// The selected visual and its snapshot entry.
    sel: Option<(VisualSel, Held)>,
    /// Why fields cannot be added to the selected visual (a reader, a command refused).
    bind: Result<(), String>,
    query: String,
    lang: Lang,
    /// The page shown (a field's Add to filters and Add to drillthrough).
    page: Option<String>,
    /// The pages a column can be added to as a drillthrough field ([`drill_pages`]).
    drill: Vec<DrillPage>,
    /// The first field drawn takes the focus (Enter or Down arrow in the search box).
    focus_first: std::cell::Cell<bool>,
    snap: std::sync::Arc<Value>,
}

/// A page a field's Add to drillthrough offers.
#[derive(Debug, Clone, PartialEq)]
struct DrillPage {
    name: String,
    label: String,
    /// The page shown (it becomes a drillthrough page if it is not one).
    current: bool,
    /// Its drillthrough fields, as `page.set_type` takes them.
    fields: Vec<String>,
}

/// Most pages Add to drillthrough lists.
const MAX_DRILL_PAGES: usize = 50;

/// The pages Add to drillthrough offers, from snapshot `snap`: the page shown `page` first
/// (unless it is a tooltip page), then the other drillthrough pages.
fn drill_pages(snap: &Value, page: Option<&str>) -> Vec<DrillPage> {
    let mut out: Vec<DrillPage> = Vec::new();
    for p in arr(snap.pointer("/report/pages")).iter().take(1000) {
        let Some(name) = s(p, "name") else { continue };
        let kind = p.get("page_type").and_then(Value::as_str).unwrap_or("report");
        let current = page == Some(name.as_str());
        if !(kind == "drillthrough" || (current && kind != "tooltip")) {
            continue;
        }
        let fields = arr(p.get("filters"))
            .iter()
            .filter(|c| c.get("how_created").and_then(Value::as_str) == Some("Drillthrough"))
            .filter_map(|c| s(c, "field"))
            .collect();
        let label = s(p, "display_name")
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| name.clone());
        let d = DrillPage {
            name,
            label,
            current,
            fields,
        };
        if current {
            out.insert(0, d);
        } else if out.len() < MAX_DRILL_PAGES {
            out.push(d);
        }
    }
    out
}

/// What a row asks for after the frame (the app is borrowed while drawing).
enum Act {
    Toggle(Field),
    Menu(&'static str, Value),
    /// Expand every table, folder and hierarchy of the pane (`true`), or collapse them all.
    ExpandAll(bool),
    /// Properties (`object_menus.rs`): the Model view's Properties pane on the object.
    Extra(crate::object_menus::Extra),
    /// A display folder's Rename: its name field in the tree (table, path).
    RenameFolder(String, String),
}

/// The keys of every folder and hierarchy of tree `nodes` (depth `depth`) of table `table`, as
/// [`nodes_ui`] names them.
fn tree_keys(nodes: &[Node], depth: usize, table: &str, out: &mut BTreeSet<String>) {
    for n in nodes {
        match n {
            Node::Folder(name, kids) => {
                out.insert(format!("f:{table}/{depth}/{name}"));
                tree_keys(kids, depth + 1, table, out);
            }
            Node::Hierarchy { name, .. } => {
                out.insert(format!("h:{table}/{name}"));
            }
            Node::Field(..) => {}
        }
    }
}

/// The keys that open every table, folder and hierarchy of snapshot `snap`'s Data pane.
fn all_keys(snap: &Value, show_hidden: bool) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for tv in arr(snap.pointer("/model/tables")).iter().take(MAX_ITEMS) {
        let table = s(tv, "name").unwrap_or_default();
        out.insert(format!("t:{table}"));
        tree_keys(&table_tree(tv, &[], show_hidden, false), 1, &table, &mut out);
    }
    out
}

fn data_pane(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let mut focus_first = false;
    let t = Tokens::of(app.prefs.theme);
    if title_row(
        ui,
        l.t("Data", "Données"),
        l.t("Collapse the Data pane", "Réduire le volet Données"),
    ) {
        app.prefs.panes.data = false;
        app.save_prefs();
        return;
    }
    ui.horizontal(|ui| {
        let w = (ui.available_width() - 30.0).max(40.0);
        let name = l.t("Search the fields", "Rechercher dans les champs");
        let r = ui.add(
            crate::text_box::TextEdit::singleline(&mut app.panes.search)
                .hint_text(l.t("Search", "Rechercher"))
                .desired_width(w),
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
        // Enter or Down arrow goes to the first match
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let down = r.has_focus() && ui.input(|i| i.key_pressed(egui::Key::ArrowDown));
        if (enter || down) && !app.panes.search.trim().is_empty() {
            focus_first = true;
        }
        let tip = if app.panes.show_hidden {
            l.t("Hide hidden fields", "Masquer les champs masqués")
        } else {
            l.t("Show hidden fields", "Afficher les champs masqués")
        };
        let icon = if app.panes.show_hidden {
            Icon::Eye
        } else {
            Icon::EyeOff
        };
        if widgets::icon_toggle(ui, icon, tip, true, app.panes.show_hidden).clicked() {
            app.panes.show_hidden = !app.panes.show_hidden;
        }
    });
    ui.add_space(4.0);
    let Some(snap) = app.loaded.as_ref().map(|x| x.snap.clone()) else {
        return;
    };
    let query = bicraft_env::letters::searched(app.panes.search.trim());
    app.panes.trees.update(&snap, app.panes.show_hidden, &query);
    let all_tables = arr(snap.pointer("/model/tables"));
    if app.panes.trees.tables.is_empty() {
        ui.label(
            egui::RichText::new(l.t("The model has no tables yet", "Le modèle n'a pas encore de table"))
                .color(t.text_dim),
        );
        return;
    }
    let page = app.page_names().get(app.active_page()).map(|p| p.0.clone());
    let cx = DataCx {
        sel: selected(app),
        bind: ribbon::state(app, "visual.bind"),
        query,
        lang: l,
        drill: drill_pages(&snap, page.as_deref()),
        page,
        focus_first: std::cell::Cell::new(focus_first),
        snap: snap.clone(),
    };
    let menu_states: Vec<(&'static str, Result<(), String>)> =
        COMMANDS.iter().map(|id| (*id, ribbon::state(app, id))).collect();
    let mut acts: Vec<Act> = Vec::new();
    let show_hidden = app.panes.show_hidden;
    let open = &mut app.panes.open;
    let folder_edit = &mut app.panes.folder_edit;
    let trees = &app.panes.trees;
    // tables left out because they are hidden or show no field (as in Desktop's Data pane)
    let mut left_out = 0usize;
    let mut reveal = false;
    egui::ScrollArea::vertical()
        .id_salt("bicraft-data-tree")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let mut at = trees.shown.iter().peekable();
            for (k, (i, table, whole)) in trees.tables.iter().enumerate() {
                let Some(tv) = all_tables.get(*i) else { continue };
                let hidden = tv.get("hidden").and_then(Value::as_bool) == Some(true);
                let entered = tv.get("entered_data").and_then(Value::as_bool) == Some(true);
                let calculated = tv.get("calculated").and_then(Value::as_bool) == Some(true);
                if hidden && !show_hidden {
                    left_out += 1;
                    continue;
                }
                if whole.is_empty() && !show_hidden {
                    // every column and measure hidden: nothing to unroll
                    left_out += 1;
                    continue;
                }
                // what the search keeps of the table (`shown` follows `tables`' order)
                let Some((_, tree)) = at.next_if(|(j, _)| *j == k) else {
                    continue;
                };
                let table = table.clone();
                let q = &cx.query;
                let key = format!("t:{table}");
                let expanded = open.contains(&key) || !q.is_empty();
                let row = tree_row(ui, 0, Icon::Table, &table, expanded, hidden, true, false);
                if let Some(r) = row {
                    if r.clicked() || keyboard::tree_toggle(ui, &r, expanded) {
                        toggle_open(open, &key);
                    }
                    crate::keyboard::context_menu(&r, |ui| {
                        let kind = TableKind {
                            hidden,
                            entered,
                            calculated,
                        };
                        table_menu(ui, &table, kind, &menu_states, cx.lang, &mut acts);
                        table_more(ui, tv, calculated, &menu_states, cx.lang, &mut acts);
                        let sel = crate::model_view::Sel::Table(table.clone());
                        if let Some(x) = crate::object_menus::properties_item(ui, sel, cx.lang) {
                            acts.push(Act::Extra(x));
                        }
                    });
                }
                if expanded {
                    let tree_cx = TreeCx {
                        tv,
                        cx: &cx,
                        states: &menu_states,
                    };
                    nodes_ui(ui, tree, 1, "", &tree_cx, open, folder_edit, &mut acts);
                }
            }
            if left_out > 0 && cx.query.is_empty() {
                ui.add_space(8.0);
                let text = crate::tr!(
                    cx.lang,
                    "Show hidden tables ({left_out})",
                    "Afficher les tables masquées ({left_out})",
                    left_out
                );
                reveal = ui
                    .add(egui::Button::new(egui::RichText::new(text).color(t.text_dim)).frame(false))
                    .clicked();
            }
        });
    if reveal {
        app.panes.show_hidden = true;
    }
    for a in acts {
        match a {
            Act::Toggle(f) => toggle_field(app, &f),
            Act::Menu(id, params) => menu_act(app, id, params),
            Act::ExpandAll(true) => app.panes.open = all_keys(&snap, app.panes.show_hidden),
            Act::ExpandAll(false) => app.panes.open.clear(),
            Act::Extra(x) => crate::object_menus::run_extra(app, x),
            Act::RenameFolder(table, path) => {
                let text = path.rsplit('\\').next().unwrap_or_default().to_string();
                app.panes.folder_edit = Some(FolderEdit {
                    table,
                    path,
                    text,
                    focus: true,
                });
            }
        }
    }
}

fn toggle_open(open: &mut BTreeSet<String>, key: &str) {
    if !open.remove(key) {
        open.insert(key.to_string());
    }
}

/// Rows drawn above and below those in view: the arrow keys go from the last one in view to the next.
const ROWS_AROUND: f32 = 4.0;

/// Passes the place of the next row of the tree, of identifier `id`, when it is out of view: a search in a
/// large model keeps thousands of rows. The row that has the focus is drawn wherever it is.
fn passed(ui: &mut Ui, id: Id) -> bool {
    let top = ui.cursor().min.y;
    let view = ui.clip_rect();
    let around = ROWS_AROUND * ROW_H;
    let near = top + ROW_H >= view.min.y - around && top <= view.max.y + around;
    if near || ui.memory(|m| m.has_focus(id)) || ui.ctx().is_being_dragged(id) {
        return false;
    }
    ui.allocate_space(vec2(ui.available_width(), ROW_H));
    true
}

/// Brings the row of `resp` into view when the keyboard just reached it.
fn reveal_focused(ui: &Ui, resp: &egui::Response) {
    if resp.gained_focus() && !ui.clip_rect().contains_rect(resp.rect) {
        resp.scroll_to_me(None);
    }
}

/// A table, folder or hierarchy row: chevron, icon, name. Click toggles it. `None`: out of view.
#[allow(clippy::too_many_arguments)]
fn tree_row(
    ui: &mut Ui,
    depth: usize,
    icon: Icon,
    name: &str,
    open: bool,
    hidden: bool,
    strong: bool,
    drag: bool,
) -> Option<egui::Response> {
    let id = ui.next_auto_id();
    if passed(ui, id) {
        return None;
    }
    DRAWN.with(|c| c.set(c.get().saturating_add(1)));
    let t = Tokens::get(ui.ctx());
    let sense = if drag {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), sense);
    reveal_focused(ui, &resp);
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
    }
    let x = rect.min.x + depth as f32 * INDENT;
    let c = pos2(x + 7.0, rect.center().y);
    let ink = if hidden { t.text_faint } else { t.text };
    let p = ui.painter();
    if open {
        widgets::chevron(p, c, 3.5, ink);
    } else {
        p.line_segment(
            [pos2(c.x - 2.0, c.y - 4.0), pos2(c.x + 2.0, c.y)],
            Stroke::new(1.2, ink),
        );
        p.line_segment(
            [pos2(c.x + 2.0, c.y), pos2(c.x - 2.0, c.y + 4.0)],
            Stroke::new(1.2, ink),
        );
    }
    let ir = Rect::from_center_size(pos2(x + 24.0, rect.center().y), vec2(16.0, 16.0));
    icons::paint(p, ir, icon, ink, hidden);
    let font = if strong {
        theme::bold(13.0)
    } else {
        theme::font(13.0)
    };
    p.text(
        pos2(x + 36.0, rect.center().y),
        Align2::LEFT_CENTER,
        clip(name, MAX_LABEL),
        font,
        ink,
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TreeItem, true, name));
    widgets::unrolled(ui.ctx(), resp.id, open);
    Some(resp)
}

/// What a table's tree rows read: the snapshot table, the pane's state and the menus' states.
struct TreeCx<'a> {
    tv: &'a Value,
    cx: &'a DataCx,
    states: &'a [(&'static str, Result<(), String>)],
}

#[allow(clippy::too_many_arguments)]
fn nodes_ui(
    ui: &mut Ui,
    nodes: &[Node],
    depth: usize,
    parent: &str,
    tcx: &TreeCx<'_>,
    open: &mut BTreeSet<String>,
    edit: &mut Option<FolderEdit>,
    acts: &mut Vec<Act>,
) {
    let (cx, states) = (tcx.cx, tcx.states);
    let table_name = s(tcx.tv, "name").unwrap_or_default();
    let table = table_name.as_str();
    // the nodes are those the search keeps (`DataTrees`): with a search, every folder is open
    let q = cx.query.as_str();
    for n in nodes {
        match n {
            Node::Folder(name, kids) => {
                let path = if parent.is_empty() {
                    name.clone()
                } else {
                    format!("{parent}\\{name}")
                };
                let key = format!("f:{table}/{depth}/{name}");
                let expanded = open.contains(&key) || !q.is_empty();
                let renaming = edit.as_ref().is_some_and(|x| x.table == table && x.path == path);
                if renaming {
                    folder_field(ui, depth, tcx, edit, acts);
                } else if let Some(r) = tree_row(ui, depth, Icon::Folder, name, expanded, false, false, false)
                {
                    if r.clicked() || keyboard::tree_toggle(ui, &r, expanded) {
                        toggle_open(open, &key);
                    }
                    crate::keyboard::context_menu(&r, |ui| folder_menu(ui, tcx, &path, acts));
                }
                if expanded {
                    nodes_ui(ui, kids, depth + 1, &path, tcx, open, edit, acts);
                }
            }
            Node::Field(f, hidden) => field_row(ui, depth, f, *hidden, cx, states, acts),
            Node::Hierarchy { name, hidden, levels } => {
                let key = format!("h:{table}/{name}");
                let expanded = open.contains(&key) || !q.is_empty();
                let row = tree_row(
                    ui,
                    depth,
                    Icon::Hierarchy,
                    name,
                    expanded,
                    *hidden,
                    false,
                    cx.bind.is_ok(),
                );
                if let Some(r) = row {
                    if r.clicked() || keyboard::tree_toggle(ui, &r, expanded) {
                        toggle_open(open, &key);
                    }
                    if r.drag_started() && cx.bind.is_ok() {
                        DragAndDrop::set_payload(
                            ui.ctx(),
                            Drag::Hierarchy(Hier {
                                table: table.to_string(),
                                name: name.clone(),
                            }),
                        );
                    }
                    crate::keyboard::context_menu(&r, |ui| {
                        let p = json!({"table": table, "name": name});
                        let mut hp = p.clone();
                        hp["hidden"] = json!(!*hidden);
                        menu_rows(
                            ui,
                            cx.lang,
                            states,
                            acts,
                            &[
                                ("measure.add", json!({"table": table}), None),
                                ("hierarchy.set", p, Some(cx.lang.t("Rename", "Renommer"))),
                                ("hierarchy.set", hp, Some(hide_text(*hidden, cx.lang))),
                            ],
                        );
                    });
                }
                if expanded {
                    for f in levels {
                        field_row(ui, depth + 1, f, *hidden, cx, states, acts);
                    }
                }
            }
        }
    }
}

/// The commands that change the display folder of every column, measure and hierarchy of
/// snapshot table `tv` inside folder `path` (its subfolders too): `to` gives an object's new
/// folder from the levels after `path`'s. One `column.set`, `measure.set` or `hierarchy.set`
/// each (an empty folder: none, the table's root).
pub(crate) fn refolder(tv: &Value, path: &str, to: impl Fn(&[&str]) -> String) -> Vec<(&'static str, Value)> {
    let table = s(tv, "name").unwrap_or_default();
    let want = folder_parts(Some(path));
    let mut out = Vec::new();
    for (key, id) in [
        ("columns", "column.set"),
        ("measures", "measure.set"),
        ("hierarchy_levels", "hierarchy.set"),
    ] {
        for o in arr(tv.get(key)).iter().take(MAX_ITEMS) {
            let Some(name) = s(o, "name") else { continue };
            let parts = folder_parts(o.get("display_folder").and_then(Value::as_str));
            if want.is_empty() || !parts.starts_with(&want) {
                continue;
            }
            let rest = parts.get(want.len()..).unwrap_or_default();
            let folder = to(rest);
            let folder = if folder.is_empty() {
                Value::Null
            } else {
                json!(folder)
            };
            out.push((
                id,
                json!({"table": table, "name": name, "display_folder": folder}),
            ));
        }
    }
    out
}

/// The command that unhides the hidden columns, measures and hierarchies of snapshot table `tv`
/// (inside display folder `path` when given): one `model.set_properties`, so one undo step
/// (G190). `None` when nothing there is hidden.
pub(crate) fn unhide_call(tv: &Value, path: Option<&str>) -> Option<Value> {
    let table = s(tv, "name").unwrap_or_default();
    let want = folder_parts(path);
    if path.is_some() && want.is_empty() {
        return None;
    }
    let mut objects = Vec::new();
    for (key, kind) in [
        ("columns", "column"),
        ("measures", "measure"),
        ("hierarchy_levels", "hierarchy"),
    ] {
        for o in arr(tv.get(key)).iter().take(MAX_ITEMS) {
            let Some(name) = s(o, "name") else { continue };
            let inside = folder_parts(o.get("display_folder").and_then(Value::as_str)).starts_with(&want);
            if inside && o.get("hidden").and_then(Value::as_bool) == Some(true) {
                objects.push(json!({"table": table, kind: name}));
            }
        }
    }
    (!objects.is_empty()).then(|| json!({"objects": objects, "props": {"hidden": false}}))
}

/// The state of a menu item that sends `calls` (the first refused command's reason).
fn calls_state(
    calls: &[(&'static str, Value)],
    states: &[(&'static str, Result<(), String>)],
) -> Result<(), String> {
    calls
        .iter()
        .map(|(id, _)| {
            states
                .iter()
                .find(|(x, _)| x == id)
                .map_or_else(|| Err("not available".to_string()), |(_, s)| s.clone())
        })
        .find(Result::is_err)
        .unwrap_or(Ok(()))
}

/// A display folder's menu ([`crate::folder_menu::items`], the same in the Data and Model
/// views' panes): New measure (in the formula bar; `measure.add` puts it in the folder), New
/// folder (its dialog), Rename (a name field in the tree), Delete (its objects and subfolders
/// move up to where it was, none deleted; one `column.set`, `measure.set` or `hierarchy.set` per
/// object) and Unhide all (its hidden objects, one `model.set_properties`).
fn folder_menu(ui: &mut Ui, tcx: &TreeCx<'_>, path: &str, acts: &mut Vec<Act>) {
    let state = |id: &str| {
        tcx.states
            .iter()
            .find(|(x, _)| *x == id)
            .map_or_else(|| Err("not available".to_string()), |(_, s)| s.clone())
    };
    use crate::folder_menu::FolderAct;
    match crate::folder_menu::items(ui, tcx.tv, path, state, tcx.cx.lang) {
        Some(FolderAct::Rename(table, path)) => acts.push(Act::RenameFolder(table, path)),
        Some(FolderAct::NewMeasure(p)) => acts.push(Act::Menu("measure.add", p)),
        Some(FolderAct::Calls(calls)) => acts.extend(calls.into_iter().map(|(id, p)| Act::Menu(id, p))),
        Some(x @ FolderAct::NewFolder(..)) => acts.push(Act::Extra(crate::object_menus::Extra::Folder(x))),
        None => {}
    }
}

/// The name field of a display folder being renamed, in its row: Enter renames it (its objects
/// move to the new folder, one command each), Escape cancels.
fn folder_field(
    ui: &mut Ui,
    depth: usize,
    tcx: &TreeCx<'_>,
    edit: &mut Option<FolderEdit>,
    acts: &mut Vec<Act>,
) {
    let l = tcx.cx.lang;
    let Some(fe) = edit.as_mut() else { return };
    let mut done = None;
    ui.horizontal(|ui| {
        ui.add_space(depth as f32 * INDENT + 16.0);
        let name = l.t("Folder name", "Nom du dossier");
        let r = ui.add(
            crate::text_box::TextEdit::singleline(&mut fe.text)
                .char_limit(256)
                .desired_width((ui.available_width() - 8.0).max(60.0)),
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
        if std::mem::take(&mut fe.focus) {
            r.request_focus();
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            done = Some(false);
        } else if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            done = Some(true);
        } else if r.lost_focus() {
            // the focus moved elsewhere: nothing renamed
            done = Some(false);
        }
    });
    let Some(ok) = done else { return };
    let new = fe.text.trim().replace(['\\', '/'], " ");
    let path = fe.path.clone();
    *edit = None;
    if !ok || new.is_empty() {
        return;
    }
    let parent: Vec<&str> = folder_parts(Some(&path))
        .split_last()
        .map(|(_, p)| p.to_vec())
        .unwrap_or_default();
    let renamed = refolder(tcx.tv, &path, |rest| {
        parent
            .iter()
            .copied()
            .chain(std::iter::once(new.as_str()))
            .chain(rest.iter().copied())
            .collect::<Vec<_>>()
            .join("\\")
    });
    if calls_state(&renamed, tcx.states).is_ok() {
        acts.extend(renamed.into_iter().map(|(id, p)| Act::Menu(id, p)));
    }
}

fn hide_text(hidden: bool, l: Lang) -> &'static str {
    if hidden {
        l.t("Unhide", "Afficher")
    } else {
        l.t("Hide", "Masquer")
    }
}

/// A field's row: its box (bound to the selected visual), its icon and name; dragged, it carries
/// the field; right-clicked, its menu.
fn field_row(
    ui: &mut Ui,
    depth: usize,
    f: &Field,
    hidden: bool,
    cx: &DataCx,
    states: &[(&'static str, Result<(), String>)],
    acts: &mut Vec<Act>,
) {
    let id = Id::unique(("bicraft-field", &f.table, &f.name, f.measure, depth));
    if !cx.focus_first.get() && passed(ui, id) {
        return;
    }
    DRAWN.with(|c| c.set(c.get().saturating_add(1)));
    let t = Tokens::get(ui.ctx());
    // with nothing selected, the box makes a new visual (Desktop)
    let can = cx.bind.is_ok();
    let checked = cx.sel.as_ref().is_some_and(|(_, v)| !is_bound(v, f).is_empty());
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
    let sense = if cx.bind.is_ok() {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let resp = ui.interact(rect, id, sense);
    if cx.focus_first.replace(false) {
        resp.request_focus();
        resp.scroll_to_me(None);
    }
    reveal_focused(ui, &resp);
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
    }
    let x = rect.min.x + depth as f32 * INDENT;
    let ink = if hidden { t.text_faint } else { t.text };
    let p = ui.painter();
    // the box
    let bx = Rect::from_center_size(pos2(x + 8.0, rect.center().y), vec2(13.0, 13.0));
    let box_ink = if can { t.text_dim } else { t.disabled };
    p.rect_stroke(
        bx,
        CornerRadius::same(2),
        Stroke::new(1.0, box_ink),
        StrokeKind::Inside,
    );
    if checked {
        p.rect_filled(bx.shrink(1.0), CornerRadius::same(2), t.accent);
        icons::paint(p, bx.shrink(1.5), Icon::Check, t.accent_text, false);
    }
    let icon = if f.measure { Icon::Calculator } else { Icon::Column };
    let ir = Rect::from_center_size(pos2(x + 26.0, rect.center().y), vec2(16.0, 16.0));
    icons::paint(p, ir, icon, ink, hidden);
    p.text(
        pos2(x + 38.0, rect.center().y),
        Align2::LEFT_CENTER,
        clip(&f.name, MAX_LABEL),
        theme::font(13.0),
        ink,
    );
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, can, checked, &f.name));
    if resp.drag_started() && cx.bind.is_ok() {
        DragAndDrop::set_payload(ui.ctx(), Drag::Field(f.clone()));
    }
    let resp = match (&cx.bind, cx.sel.is_some()) {
        (Err(why), _) => resp.on_hover_text(crate::tr!(
            cx.lang,
            "Read-only: {why}",
            "Lecture seule : {why}",
            why
        )),
        (Ok(()), false) => resp.on_hover_text(cx.lang.t(
            "Check it to make a new visual, or drag it onto the page, a visual or a well.",
            "Cochez-le pour créer un visuel, ou glissez-le sur la page, un visuel ou un emplacement.",
        )),
        _ => resp.on_hover_text(&f.text),
    };
    let kind = if f.measure {
        crate::formula::Kind::Measure
    } else {
        crate::formula::Kind::Column
    };
    if resp.clicked() && !f.of_report {
        crate::formula::pick(ui.ctx(), kind, Some(&f.table), &f.name, false);
    }
    if resp.clicked() && can {
        acts.push(Act::Toggle(f.clone()));
    }
    crate::keyboard::context_menu(&resp, |ui| {
        if f.of_report {
            report_measure_menu(ui, f, cx, states, acts);
            return;
        }
        crate::formula::menu_entry(ui, kind, &f.table, &f.name);
        let base = json!({"table": f.table, "name": f.name});
        let (rename, set, remove) = if f.measure {
            ("measure.rename", "measure.set", "measure.remove")
        } else {
            ("column.rename", "column.set", "column.remove")
        };
        // measure.remove names the measure alone (measure names are the model's)
        let remove_params = if f.measure {
            json!({"name": f.name})
        } else {
            json!({"table": f.table, "name": f.name})
        };
        let mut rp = base.clone();
        rp["update_report"] = json!(true);
        let mut hp = base;
        hp["hidden"] = json!(!hidden);
        menu_rows(
            ui,
            cx.lang,
            states,
            acts,
            &[
                ("measure.add", json!({"table": f.table}), None),
                (
                    crate::quick_dialog::QUICK,
                    json!({"base": f.text}),
                    Some(cx.lang.t("New quick measure", "Nouvelle mesure rapide")),
                ),
                (rename, rp, Some(cx.lang.t("Rename", "Renommer"))),
                (remove, remove_params, Some(delete_text(cx.lang))),
                (set, hp, Some(hide_text(hidden, cx.lang))),
                (
                    crate::tmdl_view::SCRIPT,
                    json!({"objects": [{
                        "kind": if f.measure { "measure" } else { "column" },
                        "table": f.table,
                        "name": f.name,
                    }]}),
                    None,
                ),
                // where the field comes from, back to its source (`lineage_ui.rs`)
                (crate::lineage_ui::LINEAGE, json!({"field": f.text}), None),
            ],
        );
        // New group (Edit groups on a group column): the Groups dialog (`group_dialog.rs`)
        if !f.measure {
            let grouped = cx
                .snap
                .get("model")
                .is_some_and(|m| crate::object_menus::is_group(m, &f.table, &f.name));
            menu_rows(
                ui,
                cx.lang,
                states,
                acts,
                &[
                    (
                        crate::group_dialog::GROUP,
                        json!({"table": f.table, "column": f.name}),
                        Some(crate::object_menus::group_text(grouped, cx.lang)),
                    ),
                    // the Value styles dialog (`value_styles_dialog.rs`, G152)
                    (
                        crate::value_styles_dialog::SET,
                        json!({"table": f.table, "column": f.name}),
                        Some(cx.lang.t("Value styles", "Styles des valeurs")),
                    ),
                ],
            );
        }
        add_to_menus(ui, f, cx, states, acts);
        ui.separator();
        let (table, name) = (f.table.clone(), f.name.clone());
        let sel = if f.measure {
            crate::model_view::Sel::Measure { table, name }
        } else {
            crate::model_view::Sel::Column { table, name }
        };
        if let Some(x) = crate::object_menus::properties_item(ui, sel, cx.lang) {
            acts.push(Act::Extra(x));
        }
    });
}

/// The menu of a measure the report keeps: its own commands, the model's know nothing of it.
fn report_measure_menu(
    ui: &mut Ui,
    f: &Field,
    cx: &DataCx,
    states: &[(&'static str, Result<(), String>)],
    acts: &mut Vec<Act>,
) {
    let of = json!({"table": f.table, "name": f.name});
    let rows = [
        ("report_measure.set", of.clone(), None),
        ("report_measure.remove", of, None),
    ];
    menu_rows(ui, cx.lang, states, acts, &rows);
    add_to_menus(ui, f, cx, states, acts);
}

/// What a table's menu depends on.
#[derive(Debug, Clone, Copy)]
struct TableKind {
    hidden: bool,
    /// Typed in (Enter data).
    entered: bool,
    /// A calculated table (its rows come from DAX, not from Power Query).
    calculated: bool,
}

/// A table's right-click menu: Edit formula of a calculated table, Edit data of an entered one,
/// Refresh, New measure, New column, New quick measure, Rename, Delete from model, Hide, Mark as
/// date table, Manage aggregations, Incremental refresh (not on a calculated table: it filters a
/// query), Script TMDL.
fn table_menu(
    ui: &mut Ui,
    table: &str,
    kind: TableKind,
    states: &[(&'static str, Result<(), String>)],
    l: Lang,
    acts: &mut Vec<Act>,
) {
    let TableKind {
        hidden,
        entered,
        calculated,
    } = kind;
    crate::formula::menu_entry(ui, crate::formula::Kind::Table, table, table);
    // a table typed in (Enter data): Edit data opens its grid, as in Desktop
    if entered {
        menu_rows(
            ui,
            l,
            states,
            acts,
            &[("table.entered_data", json!({"name": table}), None)],
        );
    }
    menu_rows(
        ui,
        l,
        states,
        acts,
        &[
            (
                "model.refresh",
                json!({"tables": [table]}),
                Some(crate::menus::refresh_text(l)),
            ),
            ("measure.add", json!({"table": table}), None),
            ("column.add", json!({"table": table}), None),
            (
                crate::quick_dialog::QUICK,
                json!({"table": table}),
                Some(l.t("New quick measure", "Nouvelle mesure rapide")),
            ),
            (
                "table.rename",
                json!({"name": table, "update_report": true}),
                Some(l.t("Rename", "Renommer")),
            ),
            ("table.remove", json!({"name": table}), Some(delete_text(l))),
            (
                "table.set",
                json!({"name": table, "hidden": !hidden}),
                Some(hide_text(hidden, l)),
            ),
            // its dialog asks for the date column, as Modeling › Calendars does
            (
                "table.set",
                json!({"name": table, "data_category": "Time"}),
                Some(l.t("Mark as date table", "Marquer comme table de dates")),
            ),
            // the Manage aggregations dialog
            (
                crate::aggs_dialog::COMMAND,
                json!({"table": table}),
                Some(l.t("Manage aggregations", "Gérer les agrégations")),
            ),
        ],
    );
    if !calculated {
        menu_rows(
            ui,
            l,
            states,
            acts,
            &[(
                "table.set_refresh_policy",
                json!({"table": table}),
                Some(l.t("Incremental refresh", "Actualisation incrémentielle")),
            )],
        );
    }
    menu_rows(
        ui,
        l,
        states,
        acts,
        &[(
            crate::tmdl_view::SCRIPT,
            json!({"objects": [{"kind": "table", "name": table}]}),
            None,
        )],
    );
}

/// The command that unhides every hidden column, measure and hierarchy of snapshot table `tv`
/// ([`UNHIDE`]'s params; one undo step), `None` when none is hidden.
pub(crate) fn unhide_all(tv: &Value) -> Option<Value> {
    unhide_call(tv, None)
}

/// A table's menu, after [`table_menu`] (G166): Edit query (the Power Query editor on the
/// table's query; not on a calculated table), Unhide all (its hidden columns and measures, one
/// command each), and the pane's Expand all and Collapse all (view state).
fn table_more(
    ui: &mut Ui,
    tv: &Value,
    calculated: bool,
    states: &[(&'static str, Result<(), String>)],
    l: Lang,
    acts: &mut Vec<Act>,
) {
    let table = s(tv, "name").unwrap_or_default();
    if !calculated {
        menu_rows(
            ui,
            l,
            states,
            acts,
            &[(
                "query.list",
                json!({"query": table}),
                Some(l.t("Edit query", "Modifier la requête")),
            )],
        );
    }
    if let Some(p) = unhide_all(tv) {
        let st = calls_state(&[(UNHIDE, Value::Null)], states);
        if crate::menus::item(ui, l.t("Unhide all", "Tout afficher"), &st, l) {
            acts.push(Act::Menu(UNHIDE, p));
            ui.close();
        }
    }
    ui.separator();
    if ui.button(l.t("Expand all", "Tout développer")).clicked() {
        acts.push(Act::ExpandAll(true));
        ui.close();
    }
    if ui.button(l.t("Collapse all", "Tout réduire")).clicked() {
        acts.push(Act::ExpandAll(false));
        ui.close();
    }
}

/// A column's or measure's Add to filters and Add to drillthrough (G166): an empty filter card
/// on the field, on the selected visual (`visual.filter`), the page shown (`page.filter`) or
/// every page (`report.filter`), pages and all pages for a column only, as the commands take
/// them; a column added to a page's drillthrough fields (`page.set_type` with the page's list
/// and the column), the page shown first (it becomes a drillthrough page), then the other
/// drillthrough pages.
fn add_to_menus(
    ui: &mut Ui,
    f: &Field,
    cx: &DataCx,
    states: &[(&'static str, Result<(), String>)],
    acts: &mut Vec<Act>,
) {
    let l = cx.lang;
    let state = |id: &str| {
        states
            .iter()
            .find(|(x, _)| *x == id)
            .map_or_else(|| Err("not available".to_string()), |(_, s)| s.clone())
    };
    ui.separator();
    ui.menu_button(l.t("Add to filters", "Ajouter aux filtres"), |ui| {
        ui.set_min_width(170.0);
        let st = match &cx.sel {
            Some(_) => state("visual.filter"),
            None => Err(l
                .t("select a visual first.", "sélectionnez d'abord un visuel.")
                .to_string()),
        };
        if crate::menus::item(ui, l.t("This visual", "Ce visuel"), &st, l)
            && let Some((sel, _)) = &cx.sel
        {
            acts.push(Act::Menu(
                "visual.filter",
                json!({"page": sel.page, "visual": sel.visual, "field": f.text}),
            ));
            ui.close();
        }
        if !f.measure {
            if let Some(page) = &cx.page
                && crate::menus::item(ui, l.t("This page", "Cette page"), &state("page.filter"), l)
            {
                acts.push(Act::Menu("page.filter", json!({"page": page, "field": f.text})));
                ui.close();
            }
            if crate::menus::item(
                ui,
                l.t("All pages", "Toutes les pages"),
                &state("report.filter"),
                l,
            ) {
                acts.push(Act::Menu("report.filter", json!({"field": f.text})));
                ui.close();
            }
        }
    });
    if f.measure || cx.drill.is_empty() {
        return;
    }
    ui.menu_button(l.t("Add to drillthrough", "Ajouter à l'extraction"), |ui| {
        ui.set_min_width(170.0);
        for d in &cx.drill {
            let text = if d.current {
                crate::tr!(l, "{label} (this page)", "{label} (cette page)", label = d.label)
            } else {
                d.label.clone()
            };
            let st = if d.fields.contains(&f.text) {
                Err(l
                    .t(
                        "the page drills through on this field already.",
                        "la page extrait déjà sur ce champ.",
                    )
                    .to_string())
            } else {
                state("page.set_type")
            };
            if crate::menus::item(ui, &text, &st, l) {
                let mut fields = d.fields.clone();
                fields.push(f.text.clone());
                acts.push(Act::Menu(
                    "page.set_type",
                    json!({"page": d.name, "type": "drillthrough", "fields": fields}),
                ));
                ui.close();
            }
        }
    });
}

/// Desktop's name for removing a table, column or measure from the Data pane.
fn delete_text(l: Lang) -> &'static str {
    l.t("Delete from model", "Supprimer du modèle")
}

/// Menu items (command, its parameters, a label other than the registry's); a click queues it.
fn menu_rows(
    ui: &mut Ui,
    l: Lang,
    states: &[(&'static str, Result<(), String>)],
    acts: &mut Vec<Act>,
    items: &[(&'static str, Value, Option<&'static str>)],
) {
    ui.set_min_width(170.0);
    for (id, params, label) in items {
        let Some(c) = crate::registry::find(id) else {
            continue;
        };
        let st = states
            .iter()
            .find(|(x, _)| x == id)
            .map_or_else(|| Err("not available".to_string()), |(_, s)| s.clone());
        let text = label.unwrap_or_else(|| c.text(l));
        if crate::menus::item(ui, text, &st, l) {
            acts.push(Act::Menu(c.id, params.clone()));
        }
    }
}

/// A Data pane menu's action: Hide / Unhide run at once, the others as their buttons do (the
/// form asks for the new name or the measure's expression).
fn menu_act(app: &mut App, id: &'static str, params: Value) {
    if id == "measure.add" {
        // New measure, in the formula bar (a display folder's goes into that folder)
        ribbon::invoke(app, id, params);
    } else if id == UNHIDE || params.get("hidden").is_some() || params.get("display_folder").is_some() {
        exec(app, id, params);
    } else if params.get("data_category").is_some() {
        // Mark as date table: its dialog, for the date column
        crate::mark_date_dialog::open(app, params.get("name").and_then(Value::as_str));
    } else if matches!(
        id,
        "visual.filter" | "page.filter" | "report.filter" | "page.set_type"
    ) {
        // Add to filters and Add to drillthrough: complete, run at once
        exec(app, id, params);
    } else if id == "query.list" {
        // Edit query: the Power Query editor on the table's query
        let query = params.get("query").and_then(Value::as_str).map(str::to_string);
        if let Err(why) = ribbon::state(app, id) {
            app.status = crate::tr!(app.lang, "Unavailable: {why}", "Indisponible : {why}", why);
        } else {
            crate::pq_editor::open_on(app, query);
        }
    } else if id == "column.add" {
        // New column is written in the formula bar, as New measure is (Desktop)
        let table = params.get("table").and_then(Value::as_str).map(str::to_string);
        crate::formula::new_column(app, table);
    } else {
        ribbon::invoke(app, id, params);
    }
}

/// The Format pane over a selected group: a click on one of its visuals formats that visual,
/// **Select its visuals** selects them all to format them at once.
fn group_note(app: &mut App, ui: &mut Ui, sel: &VisualSel) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.label(
        egui::RichText::new(l.t(
            "A group is selected. Click one of its visuals to format that visual, or select them \
             all to format them at once.",
            "Un groupe est sélectionné. Cliquez sur l'un de ses visuels pour le mettre en forme, \
             ou sélectionnez-les tous pour les mettre en forme ensemble.",
        ))
        .small()
        .color(t.text_dim),
    );
    let members = crate::canvas::page_items(app)
        .map(|(_, _, items)| crate::canvas::members(&items, &sel.visual))
        .unwrap_or_default();
    let name = l.t("Select its visuals", "Sélectionner ses visuels");
    let r = ui.add_enabled(!members.is_empty(), egui::Button::new(name));
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !members.is_empty(), name));
    let empty = l.t("the group has no visual", "le groupe n'a aucun visuel");
    let r = reason(r, l, &need(Ok(()), !members.is_empty(), empty));
    if r.clicked() {
        crate::canvas::select(app, &sel.page, &members);
        app.status = crate::trn!(
            l,
            members.len(),
            ["{n} visual selected", "{n} visuals selected"],
            ["{n} visuel sélectionné", "{n} visuels sélectionnés"]
        );
    }
    ui.add_space(4.0);
}

/// The box of field `f` with the selected visual: bound → unbound from every role it is in, else
/// bound to the visual's default role.
fn toggle_field(app: &mut App, f: &Field) {
    let Some((sel, v)) = selected(app) else {
        new_visual(app, new_visual_for(f), None);
        return;
    };
    let hits = is_bound(&v, f);
    if hits.is_empty() {
        bind_default(app, &sel, &v, f);
        return;
    }
    // the last first: positions of earlier ones do not move
    for (role, text, index) in hits.into_iter().rev() {
        let mut p = json!({"page": sel.page, "visual": sel.visual, "role": role});
        match text.filter(|t| !t.is_empty() && t != "(other field)") {
            Some(t) => p["field"] = json!(t),
            None => p["index"] = json!(index),
        }
        exec(app, "visual.unbind", p);
    }
}

// ----- Build pane -----

fn build_pane(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    if title_row(
        ui,
        l.t("Visualizations", "Visualisations"),
        l.t(
            "Collapse the Visualizations pane",
            "Réduire le volet Visualisations",
        ),
    ) {
        app.prefs.panes.build = false;
        app.save_prefs();
        return;
    }
    // Desktop's Build visual and Format visual sub-tabs, under the active view's name
    let tab = crate::format_pane::tabs(app, ui);
    // the theme is the report's, whatever is selected
    if tab == crate::format_pane::Tab::Theme {
        crate::theme_dialog::pane(app, ui);
        return;
    }
    let Some((sel, v)) = selected(app) else {
        let (en, fr) = match tab {
            crate::format_pane::Tab::Build => (
                "Select a visual on the page to edit its fields.",
                "Sélectionnez un visuel de la page pour modifier ses champs.",
            ),
            crate::format_pane::Tab::Format => (
                "Select a visual on the page to format it.",
                "Sélectionnez un visuel de la page pour le mettre en forme.",
            ),
            crate::format_pane::Tab::Analytics => (
                "Select a chart on the page to add analytics to it.",
                "Sélectionnez un graphique de la page pour lui ajouter des analyses.",
            ),
            crate::format_pane::Tab::Theme => return,
        };
        // nothing selected: Desktop's Format pane formats the page (its Filters pane cards)
        if tab == crate::format_pane::Tab::Format && app.loaded.is_some() {
            crate::filter_pane_ui::page_cards(app, ui);
            return;
        }
        // Desktop's gallery is there whatever is selected: a click makes a new visual
        egui::ScrollArea::vertical()
            .id_salt("bicraft-build-nothing-selected")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if tab == crate::format_pane::Tab::Build {
                    gallery(app, ui, None, "");
                    ui.add_space(6.0);
                }
                ui.label(egui::RichText::new(l.t(en, fr)).color(t.text_dim));
            });
        return;
    };
    if tab == crate::format_pane::Tab::Format {
        // a group: its visuals are formatted by clicking one of them, or all at once
        if s(&v, "type").is_none() {
            group_note(app, ui, &sel);
        }
        // the other visuals selected with it are formatted with it
        let more: Vec<(String, Value)> = crate::canvas::selection(app)
            .into_iter()
            .skip(1)
            .take(crate::format_pane::MAX_MORE)
            .filter_map(|name| {
                let other = VisualSel {
                    page: sel.page.clone(),
                    visual: name.clone(),
                };
                visual_value(app, &other).map(|x| (name, x))
            })
            .collect();
        crate::format_pane::pane(app, ui, &sel, &v, &more);
        return;
    }
    if tab == crate::format_pane::Tab::Analytics {
        crate::analytics_pane::pane(app, ui, &sel, &v);
        return;
    }
    let Some(vtype) = s(&v, "type") else {
        ui.label(
            egui::RichText::new(l.t("A group has no fields.", "Un groupe n'a pas de champ."))
                .color(t.text_dim),
        );
        return;
    };
    gallery(app, ui, Some(&sel), &vtype);
    ui.add_space(6.0);
    let edit = ribbon::state(app, "visual.bind");
    let agg_state = ribbon::state(app, "visual.set_aggregation");
    let roles = roles_of(&v);
    let items = items_of(&v);
    let model = app.loaded.as_ref().map(|x| x.snap.clone());
    let mut renaming = app.panes.renaming.take();
    crate::date_axis::ask(app, &vtype, &items);
    let moments = app.panes.moments.clone();
    let mut kept = None;
    let payload = dragging(ui.ctx());
    let mut act: Option<(&'static str, Value)> = None;
    egui::ScrollArea::vertical()
        .id_salt("bicraft-build-wells")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if roles.is_empty() {
                ui.label(
                    egui::RichText::new(
                        l.t("This visual takes no fields.", "Ce visuel ne prend pas de champ."),
                    )
                    .color(t.text_dim),
                );
            }
            let wells: Vec<(String, String)> = roles
                .iter()
                .map(|r| {
                    let cap = r.label.clone();
                    (r.name.clone(), cap.unwrap_or_else(|| caption(&vtype, &r.name, l)))
                })
                .collect();
            for (role, (_, cap)) in roles.iter().zip(&wells) {
                let in_role: Vec<&Item> = items
                    .iter()
                    .filter(|i| i.role.eq_ignore_ascii_case(&role.name))
                    .collect();
                let well = Well {
                    sel: &sel,
                    role,
                    cap,
                    items: &in_role,
                    edit: &edit,
                    agg: &agg_state,
                    payload: payload.as_ref(),
                    model: model.as_deref(),
                    vtype: &vtype,
                    wells: &wells,
                    lang: l,
                };
                if let Some(a) = well_ui(ui, &well, &mut renaming) {
                    act = Some(a);
                }
                if edit.is_ok() && role.name.eq_ignore_ascii_case("Category") {
                    for (i, it) in in_role.iter().enumerate() {
                        match crate::date_axis::offer(ui, &moments, &sel, it, i, l) {
                            Some(Ok(p)) => act = Some((crate::date_axis::COMMAND, p)),
                            Some(Err(column)) => kept = Some(column),
                            None => {}
                        }
                    }
                }
                ui.add_space(6.0);
            }
        });
    app.panes.renaming = renaming;
    if let Some(column) = kept {
        crate::date_axis::keep(app, column);
    }
    match act {
        // the sparkline dialog is the command's form
        Some((id @ ("visual.add_sparkline" | "visual.edit_sparkline"), p)) => crate::form::open(app, id, p),
        // a well field's Conditional formatting: the dialog, drawn by the Format tab
        Some((crate::conditional_dialog::COMMAND, p)) => crate::conditional_dialog::open_from_well(app, &p),
        // a well field's New quick measure: the dialog, the field as its base
        Some((id @ crate::quick_dialog::QUICK, p)) => ribbon::invoke(app, id, p),
        Some((id, p)) => {
            exec(app, id, p);
        }
        None => {}
    }
}

/// The common visual types, in the picker's order, with BIcraft's names (EN, FR).
const COMMON_TYPES: &[(&str, &str, &str)] = &[
    ("tableEx", "Table", "Tableau"),
    ("pivotTable", "Matrix", "Matrice"),
    ("card", "Card", "Carte"),
    ("multiRowCard", "Multi-row card", "Carte multiligne"),
    ("slicer", "Slicer", "Segment"),
    (
        "clusteredColumnChart",
        "Clustered column chart",
        "Colonnes groupées",
    ),
    ("columnChart", "Stacked column chart", "Colonnes empilées"),
    ("clusteredBarChart", "Clustered bar chart", "Barres groupées"),
    ("barChart", "Stacked bar chart", "Barres empilées"),
    ("lineChart", "Line chart", "Courbes"),
    ("areaChart", "Area chart", "Aires"),
    (
        "lineClusteredColumnComboChart",
        "Line and clustered column chart",
        "Courbes et colonnes groupées",
    ),
    (
        "lineStackedColumnComboChart",
        "Line and stacked column chart",
        "Courbes et colonnes empilées",
    ),
    ("pieChart", "Pie chart", "Secteurs"),
    ("donutChart", "Donut chart", "Anneau"),
    ("scatterChart", "Scatter chart", "Nuage de points"),
    ("treemap", "Treemap", "Carte proportionnelle"),
    ("funnel", "Funnel", "Entonnoir"),
    ("waterfallChart", "Waterfall chart", "Cascade"),
    ("gauge", "Gauge", "Jauge"),
    ("kpi", "KPI", "Indicateur clé"),
];

/// The other built-in visual types, by name (EN, FR): the gallery lists them after
/// [`COMMON_TYPES`]; the panes and dialogs that name a visual use both.
const OTHER_TYPES: &[(&str, &str, &str)] = &[
    ("actionButton", "Button", "Bouton"),
    ("advancedSlicerVisual", "Button slicer", "Segment à boutons"),
    ("aiNarratives", "Narrative", "Texte narratif"),
    ("azureMap", "Azure map", "Carte Azure"),
    ("basicShape", "Shape", "Forme"),
    ("bookmarkNavigator", "Bookmark navigator", "Navigateur de signets"),
    ("cardVisual", "Card (new)", "Carte (nouvelle)"),
    (
        "decompositionTreeVisual",
        "Decomposition tree",
        "Arbre de décomposition",
    ),
    ("filledMap", "Filled map", "Carte choroplèthe"),
    ("ganttChart", "Gantt chart", "Diagramme de Gantt"),
    (
        "hundredPercentStackedAreaChart",
        "100% stacked area chart",
        "Aires empilées 100 %",
    ),
    (
        "hundredPercentStackedBarChart",
        "100% stacked bar chart",
        "Barres empilées 100 %",
    ),
    (
        "hundredPercentStackedColumnChart",
        "100% stacked column chart",
        "Colonnes empilées 100 %",
    ),
    ("image", "Image", "Image"),
    ("keyDriversVisual", "Key influencers", "Influenceurs clés"),
    ("listSlicer", "List slicer", "Segment en liste"),
    ("map", "Map", "Carte géographique"),
    ("pageNavigator", "Page navigator", "Navigateur de pages"),
    ("pythonVisual", "Python visual", "Visuel Python"),
    ("qnaVisual", "Questions and answers", "Questions et réponses"),
    ("rdlVisual", "Paginated report", "Rapport paginé"),
    ("ribbonChart", "Ribbon chart", "Graphique à rubans"),
    ("scorecard", "Metrics", "Métriques"),
    ("scriptVisual", "R visual", "Visuel R"),
    ("shape", "Shape", "Forme"),
    ("shapeMap", "Shape map", "Carte de formes"),
    ("stackedAreaChart", "Stacked area chart", "Aires empilées"),
    ("textSlicer", "Text slicer", "Segment de texte"),
    ("textbox", "Text box", "Zone de texte"),
];

/// A built-in visual type's name (`None`: a custom visual's, or unknown).
pub fn type_label(name: &str, l: Lang) -> Option<&'static str> {
    COMMON_TYPES
        .iter()
        .chain(OTHER_TYPES)
        .find(|(n, _, _)| *n == name)
        .map(|(_, en, fr)| l.t(en, fr))
}

/// What the panes and dialogs call visual `v` of the snapshot: its title, else its type's name,
/// with the field a slicer filters ("Slicer: Region") so that two of them are told apart. Never
/// the name the file gives a type.
pub fn visual_label(app: &App, v: &Value) -> String {
    let l = app.lang;
    if let Some(t) = s(v, "title").filter(|t| !t.trim().is_empty()) {
        return t;
    }
    let Some(ty) = s(v, "type") else {
        return l.t("Group", "Groupe").to_string();
    };
    let name = type_label(&ty, l)
        .map(str::to_string)
        .or_else(|| {
            crate::custom_visuals::gallery_entries(app)
                .into_iter()
                .find(|e| e.visual_type.eq_ignore_ascii_case(&ty))
                .map(|e| e.label)
        })
        .unwrap_or_else(|| l.t("Custom visual", "Visuel personnalisé").to_string());
    match items_of(v).into_iter().next() {
        // (BIcraft's own has its word in the middle of its type)
        Some(f) if ty.to_lowercase().contains("slicer") => {
            crate::tr!(l, "{name}: {field}", "{name} : {field}", name, field = f.label)
        }
        _ => name,
    }
}

/// `r` with why its control is greyed as tooltip, when `st` says so (a control drawn greyed or
/// disabled).
pub(crate) fn reason(r: egui::Response, l: Lang, st: &Result<(), String>) -> egui::Response {
    r.why_state(l, st)
}

/// `st`, or `why` when the command can run but `ok` does not hold.
pub(crate) fn need(st: Result<(), String>, ok: bool, why: &str) -> Result<(), String> {
    st.and_then(|()| if ok { Ok(()) } else { Err(why.to_string()) })
}

/// The built-in types that take fields, in the gallery's order: the common ones in
/// [`COMMON_TYPES`]' order, then the others by name.
fn built_in_types(app: &App, l: Lang) -> Vec<(String, String)> {
    let mut types: Vec<(String, String)> = app
        .loaded
        .as_ref()
        .map(|x| {
            arr(x.snap.pointer("/report/visual_types"))
                .iter()
                .take(200)
                .filter_map(|t| {
                    let n = s(t, "name")?;
                    let d = type_label(&n, l)
                        .map(str::to_string)
                        .or_else(|| s(t, "display_name").filter(|d| !d.is_empty()))
                        .unwrap_or_else(|| n.clone());
                    Some((n, d))
                })
                .collect()
        })
        .unwrap_or_default();
    types.sort_by_key(|(n, d)| {
        let rank = COMMON_TYPES
            .iter()
            .position(|(x, _, _)| x == n)
            .unwrap_or(COMMON_TYPES.len());
        (rank, d.to_lowercase())
    });
    types
}

/// The Build view's gallery of built-in types, as Desktop's grid of icons: fixed cells, as many
/// a row as the pane holds (five at least), the selected visual's type marked. A click switches the selected visual's type, or adds a new
/// visual of that type when nothing is selected.
fn gallery(app: &mut App, ui: &mut Ui, sel: Option<&VisualSel>, current: &str) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let types = built_in_types(app, l);
    if types.is_empty() {
        return;
    }
    // BIcraft's visuals and the report's own custom visuals after the built-in ones, with their
    // icon
    let customs = crate::custom_visuals::gallery_entries(app);
    // BIcraft's visuals with a drawing of their own paint it; the others show their package's icon
    let drawn: Vec<bool> = customs
        .iter()
        .map(|c| c.bicraft && bicraft_visuals::icons::bicraft_visual_icon(&c.name).is_some())
        .collect();
    let icons: Vec<Option<egui::TextureId>> = customs
        .iter()
        .zip(&drawn)
        .map(|(c, &drawn)| {
            c.icon
                .as_deref()
                .filter(|_| !drawn)
                .and_then(|id| crate::custom_visuals::icon(app, ui.ctx(), id))
        })
        .collect();
    let state = if sel.is_some() {
        ribbon::state(app, "visual.set_type")
    } else {
        ribbon::state(app, "visual.add")
    };
    let enabled = state.is_ok();
    // fixed cells a little larger than the icon, as many a row as the pane's width holds
    let gap = 2.0;
    let cell = 30.0;
    let cols = (((ui.available_width() + gap) / (cell + gap)).floor() as usize).max(5);
    let w = cell;
    let mut picked: Option<String> = None;
    let heat = ribbon::state(app, crate::heat_grid_ui::COMMAND);
    let mut grid_picked = false;
    // Desktop's gallery is tall; our panes are shorter, so it scrolls and keeps room for the
    // wells under it (a third of the pane at most).
    let h = (ui.available_height() * 0.34).clamp(80.0, 400.0);
    egui::ScrollArea::vertical()
        .id_salt("bicraft-visual-gallery")
        .max_height(h)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new("bicraft-visual-gallery-grid")
                .num_columns(cols)
                .min_col_width(cell)
                .spacing(vec2(gap, gap))
                .show(ui, |ui| {
                    for (i, (n, d)) in types.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(
                            vec2(w, 28.0),
                            if enabled { Sense::click() } else { Sense::hover() },
                        );
                        let on = n == current;
                        if on {
                            ui.painter().rect_filled(rect, CornerRadius::same(4), t.selected);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(4),
                                Stroke::new(1.0, t.border),
                                StrokeKind::Inside,
                            );
                        } else if resp.hovered() && enabled {
                            ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
                        }
                        icons::paint_visual_type(
                            ui.painter(),
                            Rect::from_center_size(rect.center(), vec2(22.0, 22.0)),
                            n,
                            t.text,
                            !enabled,
                        );
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, enabled, on, d.as_str())
                        });
                        let tip = if d == n { n.clone() } else { format!("{d}\n{n}") };
                        let resp = resp.on_hover_text(tip);
                        if enabled {
                            if resp.clicked() {
                                picked = Some(n.clone());
                            }
                        } else if let Err(why) = &state {
                            resp.why_disabled(crate::tr!(
                                l,
                                "Unavailable: {why}",
                                "Indisponible : {why}",
                                why
                            ));
                        }
                        if (i + 1) % cols == 0 {
                            ui.end_row();
                        }
                    }
                    let mut i = types.len();
                    for ((c, tex), &drawn) in customs.iter().zip(&icons).zip(&drawn) {
                        let (rect, resp) = ui.allocate_exact_size(
                            vec2(w, 28.0),
                            if enabled { Sense::click() } else { Sense::hover() },
                        );
                        let on = c.visual_type.eq_ignore_ascii_case(current);
                        if on {
                            ui.painter().rect_filled(rect, CornerRadius::same(4), t.selected);
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(4),
                                Stroke::new(1.0, t.border),
                                StrokeKind::Inside,
                            );
                        } else if resp.hovered() && enabled {
                            ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
                        }
                        let icon_rect = Rect::from_center_size(rect.center(), vec2(20.0, 20.0));
                        match tex {
                            // BIcraft's visuals: their drawing in the theme's ink, as the
                            // built-in types (their package's icon is the same drawing)
                            _ if drawn => icons::paint_visual_type(
                                ui.painter(),
                                Rect::from_center_size(rect.center(), vec2(22.0, 22.0)),
                                &c.name,
                                t.text,
                                !enabled,
                            ),
                            Some(tex) => {
                                let tint = if enabled {
                                    egui::Color32::WHITE
                                } else {
                                    egui::Color32::from_white_alpha(110)
                                };
                                ui.painter().image(
                                    *tex,
                                    icon_rect,
                                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                    tint,
                                );
                            }
                            // no icon in the package: the generic picture of a visual
                            None => {
                                icons::paint_visual_type(ui.painter(), icon_rect, &c.name, t.text, !enabled)
                            }
                        }
                        let label = c.label.clone();
                        resp.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::Button, enabled, on, label.as_str())
                        });
                        let resp = resp.on_hover_text(format!(
                            "{}\n{}",
                            c.label,
                            if c.bicraft {
                                l.t("BIcraft visual", "Visuel BIcraft")
                            } else {
                                l.t("Custom visual", "Visuel personnalisé")
                            }
                        ));
                        if enabled {
                            if resp.clicked() {
                                picked = Some(c.name.clone());
                            }
                        } else if let Err(why) = &state {
                            resp.why_disabled(crate::tr!(
                                l,
                                "Unavailable: {why}",
                                "Indisponible : {why}",
                                why
                            ));
                        }
                        i += 1;
                        if i.is_multiple_of(cols) {
                            ui.end_row();
                        }
                    }
                    // a heat grid: a matrix, its colours, sizes and order set in one step
                    let (rect, resp) = ui.allocate_exact_size(
                        vec2(w, 28.0),
                        if heat.is_ok() {
                            Sense::click()
                        } else {
                            Sense::hover()
                        },
                    );
                    if resp.hovered() && heat.is_ok() {
                        ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
                    }
                    icons::paint_visual_type(
                        ui.painter(),
                        Rect::from_center_size(rect.center(), vec2(22.0, 22.0)),
                        crate::heat_grid_ui::PICTURE,
                        t.text,
                        heat.is_err(),
                    );
                    let label = crate::heat_grid_ui::name(l);
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, heat.is_ok(), label));
                    let resp = resp.on_hover_text(format!(
                        "{label}\n{}",
                        l.t(
                            "Two columns and a value: a matrix coloured by its values",
                            "Deux colonnes et une valeur : une matrice colorée par ses valeurs"
                        )
                    ));
                    grid_picked = resp.clicked() && heat.is_ok();
                    resp.why_state(l, &heat);
                    i += 1;
                    if i.is_multiple_of(cols) {
                        ui.end_row();
                    }
                    // Desktop's "…" cell: Import a visual from a file, Remove a custom visual
                    let (rect, resp) = ui.allocate_exact_size(vec2(w, 28.0), Sense::click());
                    if resp.hovered() {
                        ui.painter().rect_filled(rect, CornerRadius::same(4), t.hover);
                    }
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "…",
                        egui::FontId::proportional(16.0),
                        t.text,
                    );
                    let more = l.t("More visuals", "Plus de visuels");
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, more));
                    let resp = resp.on_hover_text(more);
                    egui::Popup::menu(&resp).show(|ui| crate::custom_visuals::more_menu(app, ui));
                    i += 1;
                    if !i.is_multiple_of(cols) {
                        ui.end_row();
                    }
                });
        });
    if grid_picked {
        crate::heat_grid_ui::pick(app, sel);
        return;
    }
    let Some(n) = picked else { return };
    match sel {
        Some(sel) => {
            exec(
                app,
                "visual.set_type",
                json!({"page": sel.page, "visual": sel.visual, "visual_type": n}),
            );
        }
        None => add_visual(app, &n),
    }
}

/// Adds a visual of type `ty` (picked in the gallery with nothing selected, or New visual's): at the first free spot
/// of the page shown, then selects it.
pub(crate) fn add_visual(app: &mut App, ty: &str) {
    if let Err(why) = ribbon::state(app, "visual.add") {
        app.status = crate::tr!(app.lang, "Unavailable: {why}", "Indisponible : {why}", why);
        return;
    }
    let Some(page) = app.loaded.as_ref().and_then(|l| {
        l.snap
            .pointer(&format!("/report/pages/{}", app.active_page()))
            .cloned()
    }) else {
        return;
    };
    let Some(name) = s(&page, "name") else { return };
    let (w, h) = NEW_SIZE;
    let r = free_place(&page, w, h);
    let p = json!({"page": name, "visual_type": ty, "x": r.min.x.round(), "y": r.min.y.round(),
                   "width": r.width(), "height": r.height()});
    app.run(
        Call {
            id: "visual.add",
            params: p,
        },
        Then::SelectVisual,
    );
}

/// What one well needs to draw itself.
struct Well<'a> {
    sel: &'a VisualSel,
    role: &'a Role,
    cap: &'a str,
    items: &'a [&'a Item],
    edit: &'a Result<(), String>,
    agg: &'a Result<(), String>,
    payload: Option<&'a Drag>,
    model: Option<&'a Value>,
    /// The visual's type (a matrix offers column and row totals).
    vtype: &'a str,
    /// Every well of the visual, by its role and its name.
    wells: &'a [(String, String)],
    lang: Lang,
}

/// The conditional formats a table's or matrix's value takes from its well's menu: the
/// `visual.conditional` target and its name (EN, FR), as the Format pane's fx buttons name them.
const CF_TARGETS: &[(&str, &str, &str)] = &[
    ("background", "Background color", "Couleur d'arrière-plan"),
    ("font_color", "Font color", "Couleur de police"),
    ("data_bars", "Data bars", "Barres de données"),
    ("icon", "Icons", "Icônes"),
    ("web_url", "Web URL", "URL web"),
];

/// The field a well item gives the quick measure dialog as its base: a measure's text, a
/// column's (summarized or not) `Table[Column]`; `None` for a hierarchy level or a sparkline.
fn quick_base(it: &Item) -> Option<String> {
    match (it.kind.as_str(), &it.table, &it.name) {
        ("measure", ..) if !it.text.is_empty() => Some(it.text.clone()),
        ("column" | "aggregation", Some(t), Some(n)) => Some(column_text(t, n)),
        _ => None,
    }
}

/// Whether column `table[name]` of the snapshot's model holds numbers.
fn numeric_column(model: Option<&Value>, table: Option<&str>, name: Option<&str>) -> bool {
    let (Some(m), Some(t), Some(n)) = (model, table, name) else {
        return false;
    };
    arr(m.pointer("/model/tables"))
        .iter()
        .find(|x| x.get("name").and_then(Value::as_str) == Some(t))
        .and_then(|x| {
            arr(x.get("columns"))
                .iter()
                .find(|c| c.get("name").and_then(Value::as_str) == Some(n))
                .and_then(|c| c.get("data_type").and_then(Value::as_str))
                .map(|d| matches!(d, "int64" | "double" | "decimal"))
        })
        .unwrap_or(false)
}

/// One well: its caption, its fields (drag, aggregation, ×) and the drop target. Returns the
/// command to run.
fn well_ui(ui: &mut Ui, w: &Well<'_>, rename: &mut Option<Rename>) -> Option<(&'static str, Value)> {
    let t = Tokens::get(ui.ctx());
    let l = w.lang;
    let mut act = None;
    let top = ui.cursor().min.y;
    // the caption: the well's name in the accessibility tree
    let (cap_rect, cap_resp) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
    ui.painter().text(
        pos2(cap_rect.min.x, cap_rect.center().y),
        Align2::LEFT_CENTER,
        w.cap,
        theme::bold(12.0),
        t.text_dim,
    );
    cap_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, w.cap));
    let _ = cap_resp.on_hover_text(well_tip(w.role, l));
    let mut rows: Vec<Rect> = Vec::new();
    for (i, it) in w.items.iter().enumerate() {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H + 2.0), Sense::hover());
        rows.push(rect);
        let id = Id::unique(("bicraft-well-item", &w.sel.visual, &w.role.name, i));
        let resp = ui.interact(
            rect,
            id,
            if w.edit.is_ok() {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            },
        );
        let fill = if resp.hovered() { t.hover } else { t.field_bg };
        let body = rect.shrink2(vec2(0.0, 1.0));
        ui.painter().rect_filled(body, CornerRadius::same(4), fill);
        ui.painter().rect_stroke(
            body,
            CornerRadius::same(4),
            Stroke::new(1.0, t.border),
            StrokeKind::Inside,
        );
        let icon = if it.kind == "measure" {
            Icon::Calculator
        } else if it.kind == "sparkline" {
            Icon::Chart
        } else if it.kind == "other" || it.kind == "hierarchy_level" {
            Icon::Hierarchy
        } else {
            Icon::Column
        };
        icons::paint(
            ui.painter(),
            Rect::from_center_size(pos2(body.min.x + 12.0, body.center().y), vec2(14.0, 14.0)),
            icon,
            t.text,
            false,
        );
        // right side: × then the aggregation menu
        let x_rect = Rect::from_center_size(pos2(body.max.x - 12.0, body.center().y), vec2(18.0, 18.0));
        // a grouping well shows its columns as they are: no aggregation there
        let column =
            matches!(it.kind.as_str(), "column" | "aggregation") && w.role.kind != RoleKind::Grouping;
        let agg_rect = Rect::from_min_max(
            pos2(x_rect.min.x - 92.0, body.min.y + 2.0),
            pos2(x_rect.min.x - 4.0, body.max.y - 2.0),
        );
        let label_max = if column { agg_rect.min.x } else { x_rect.min.x } - 4.0;
        let label_rect = Rect::from_min_max(pos2(body.min.x + 24.0, body.min.y), pos2(label_max, body.max.y));
        let field = (!matches!(it.kind.as_str(), "other" | "hierarchy_level" | "sparkline")
            && !it.text.is_empty())
        .then(|| it.text.clone());
        if resp.clicked()
            && it.kind == "measure"
            && let Some(n) = &it.name
        {
            crate::formula::pick(
                ui.ctx(),
                crate::formula::Kind::Measure,
                it.table.as_deref(),
                n,
                false,
            );
        }
        let target = |p: &mut Value| match &field {
            Some(f) => p["field"] = json!(f),
            None => p["index"] = json!(i),
        };
        let here =
            |r: &Rename| r.visual == w.sel.visual && r.role.eq_ignore_ascii_case(&it.role) && r.index == i;
        let renaming = rename.as_ref().is_some_and(here);
        let mut cut = false;
        if renaming && let Some(r) = rename.as_mut() {
            // "Rename for this visual": Enter or leaving the box keeps the name, Escape drops it
            let te_id = id.with("rename");
            let te = ui.put(
                label_rect,
                crate::text_box::TextEdit::singleline(&mut r.text)
                    .id(te_id)
                    .font(theme::font(12.0))
                    .margin(egui::Margin::symmetric(2, 2)),
            );
            let rl = crate::tr!(
                l,
                "Rename for this visual: {label}",
                "Renommer pour ce visuel : {label}",
                label = it.label
            );
            te.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &rl));
            if !r.focused {
                te.request_focus();
                r.focused = true;
            }
            let escape = ui.input(|x| x.key_pressed(egui::Key::Escape));
            if escape {
                *rename = None;
            } else if te.lost_focus() {
                let name = r.text.trim().to_string();
                if name != it.label {
                    let mut p = json!({"page": w.sel.page, "visual": w.sel.visual, "role": it.role,
                                       "name": if name.is_empty() { Value::Null } else { json!(name) }});
                    target(&mut p);
                    act = Some(("visual.rename_field", p));
                }
                *rename = None;
            }
        } else {
            // cut with an ellipsis where it does not fit, shown whole on hover
            let shown = crate::pq_deps::fit_text(ui, &it.label, theme::font(12.0), label_rect.width());
            cut = shown != it.label;
            ui.painter().with_clip_rect(label_rect).text(
                pos2(label_rect.min.x, body.center().y),
                Align2::LEFT_CENTER,
                shown,
                theme::font(12.0),
                t.text,
            );
        }
        let full = crate::tr!(
            l,
            "{label} in {cap}",
            "{label} dans {cap}",
            label = it.label,
            cap = w.cap
        );
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, w.edit.is_ok(), &full));
        let resp = reason(resp, l, w.edit);
        let resp = if cut { resp.on_hover_text(&it.label) } else { resp };
        let start_rename = |rename: &mut Option<Rename>| {
            *rename = Some(Rename {
                visual: w.sel.visual.clone(),
                role: it.role.clone(),
                index: i,
                text: it.label.clone(),
                focused: false,
            });
        };
        if w.edit.is_ok() && resp.double_clicked() {
            start_rename(rename);
        }
        if w.edit.is_ok() {
            let mut menu_rename = false;
            let mut menu_restore = false;
            let mut menu_show_as: Option<&'static str> = None;
            let mut menu_show_all: Option<bool> = None;
            let mut menu_spark = false;
            let mut menu_remove = false;
            let mut menu_move: Option<usize> = None;
            let mut menu_well: Option<&str> = None;
            let mut menu_cf: Option<(&'static str, &'static str)> = None;
            let mut menu_quick = false;
            let mut menu_dates: Option<Value> = None;
            let value = matches!(it.kind.as_str(), "measure" | "aggregation");
            let category = matches!(it.kind.as_str(), "column" | "hierarchy_level");
            // Desktop's "Add a sparkline" on a table's or matrix's value, "Edit sparkline" on one
            let tabular = matches!(w.vtype, "tableEx" | "pivotTable");
            crate::keyboard::context_menu(&resp, |ui| {
                ui.set_min_width(170.0);
                if ui
                    .button(l.t("Rename for this visual", "Renommer pour ce visuel"))
                    .clicked()
                {
                    menu_rename = true;
                    ui.close();
                }
                if it.display_name.is_some()
                    && ui
                        .button(l.t("Restore the field's name", "Rétablir le nom du champ"))
                        .clicked()
                {
                    menu_restore = true;
                    ui.close();
                }
                // the item's × button
                if ui.button(l.t("Remove field", "Retirer le champ")).clicked() {
                    menu_remove = true;
                    ui.close();
                }
                menu_move = move_items(ui, l, i, w.items.len());
                // what a drag between two wells does
                let others = w.wells.iter().filter(|(r, _)| !r.eq_ignore_ascii_case(&it.role));
                if w.wells.len() > 1 {
                    ui.menu_button(l.t("Move to", "Déplacer vers"), |ui| {
                        ui.set_min_width(150.0);
                        for (role, cap) in others {
                            if ui.button(cap).clicked() {
                                menu_well = Some(role);
                                ui.close();
                            }
                        }
                    });
                }
                if w.role.kind != RoleKind::Measure && crate::date_axis::offered(w.model, it) {
                    menu_dates = crate::date_axis::menu(ui, w.sel, it, i, l);
                }
                // Desktop's "Show value as" (a value) and "Show items with no data" (a category)
                if value {
                    ui.separator();
                    ui.menu_button(l.t("Show value as", "Afficher la valeur comme"), |ui| {
                        ui.set_min_width(190.0);
                        for (code, en, fr, matrix) in SHOW_VALUE_AS {
                            if *matrix && w.vtype != "pivotTable" {
                                continue;
                            }
                            let on = it.show_as.as_deref().unwrap_or("none") == *code;
                            if ui.add(egui::Button::selectable(on, l.t(en, fr))).clicked() {
                                if !on {
                                    menu_show_as = Some(code);
                                }
                                ui.close();
                            }
                        }
                    });
                }
                if (value && tabular) || it.spark.is_some() {
                    ui.separator();
                    let label = if it.spark.is_some() {
                        l.t("Edit sparkline…", "Modifier le graphique sparkline…")
                    } else {
                        l.t("Add a sparkline…", "Ajouter un graphique sparkline…")
                    };
                    if ui.button(label).clicked() {
                        menu_spark = true;
                        ui.close();
                    }
                }
                // Desktop's "Conditional formatting" (a table's or matrix's value: the dialog on
                // that series) and "New quick measure" (the dialog with the field as its base)
                ui.separator();
                if tabular && it.role == "Values" {
                    ui.menu_button(
                        l.t("Conditional formatting", "Mise en forme conditionnelle"),
                        |ui| {
                            ui.set_min_width(170.0);
                            for (target, en, fr) in CF_TARGETS {
                                if ui.button(l.t(en, fr)).clicked() {
                                    menu_cf = Some((target, l.t(en, fr)));
                                    ui.close();
                                }
                            }
                        },
                    );
                } else {
                    let why = l.t(
                        "this visual's conditional formatting is in the Format pane, by the fx buttons.",
                        "la mise en forme conditionnelle de ce visuel est dans le volet Format, par les boutons fx.",
                    );
                    crate::menus::item(
                        ui,
                        l.t("Conditional formatting", "Mise en forme conditionnelle"),
                        &Err(why.to_string()),
                        l,
                    );
                }
                if quick_base(it).is_some()
                    && ui
                        .button(l.t("New quick measure", "Nouvelle mesure rapide"))
                        .clicked()
                {
                    menu_quick = true;
                    ui.close();
                }
                if category {
                    ui.separator();
                    let mut on = it.show_all;
                    if ui
                        .checkbox(
                            &mut on,
                            l.t("Show items with no data", "Afficher les éléments sans données"),
                        )
                        .clicked()
                    {
                        menu_show_all = Some(on);
                        ui.close();
                    }
                }
            });
            if menu_spark {
                // a form: the Y axis prefilled, the X axis and the look chosen there
                act = Some(match it.spark {
                    Some(i) => (
                        "visual.edit_sparkline",
                        json!({"page": w.sel.page, "visual": w.sel.visual, "index": i}),
                    ),
                    None => (
                        "visual.add_sparkline",
                        json!({"page": w.sel.page, "visual": w.sel.visual, "y": it.text}),
                    ),
                });
            }
            if let Some((cf_target, name)) = menu_cf {
                act = Some((
                    crate::conditional_dialog::COMMAND,
                    json!({"page": w.sel.page, "visual": w.sel.visual, "target": cf_target,
                           "series": it.text, "name": name}),
                ));
            }
            if let Some(p) = menu_dates {
                act = Some((crate::date_axis::COMMAND, p));
            }
            if menu_quick && let Some(base) = quick_base(it) {
                act = Some((crate::quick_dialog::QUICK, json!({"base": base})));
            }
            if let Some(code) = menu_show_as {
                let mut p = json!({"page": w.sel.page, "visual": w.sel.visual, "role": it.role, "as": code});
                target(&mut p);
                act = Some(("visual.show_value_as", p));
            }
            if let Some(show) = menu_show_all {
                act = Some((
                    "visual.show_items_no_data",
                    json!({"page": w.sel.page, "visual": w.sel.visual, "role": it.role, "show": show}),
                ));
            }
            if menu_rename {
                start_rename(rename);
            }
            if menu_restore {
                let mut p =
                    json!({"page": w.sel.page, "visual": w.sel.visual, "role": it.role, "name": null});
                target(&mut p);
                act = Some(("visual.rename_field", p));
            }
            if menu_remove {
                let mut p = json!({"page": w.sel.page, "visual": w.sel.visual, "role": it.role});
                target(&mut p);
                act = Some(("visual.unbind", p));
            }
            if let Some(to) = menu_well {
                let mut p = json!({"page": w.sel.page, "visual": w.sel.visual, "role": it.role,
                                   "to_role": to, "replace": true});
                target(&mut p);
                act = Some(("visual.move_field", p));
            }
            if let Some(to) = menu_move {
                let mut p = json!({"page": w.sel.page, "visual": w.sel.visual, "role": it.role,
                                   "to_index": to});
                target(&mut p);
                act = Some(("visual.move_field", p));
            }
        }
        if w.edit.is_ok() {
            if resp.dragged() && crate::press::drags(ui.ctx()) {
                DragAndDrop::set_payload(
                    ui.ctx(),
                    Drag::Bound(Bound {
                        page: w.sel.page.clone(),
                        visual: w.sel.visual.clone(),
                        role: it.role.clone(),
                        index: i,
                        field: field.clone(),
                        label: it.label.clone(),
                    }),
                );
            }
            let remove_tip = crate::tr!(
                l,
                "Remove {label} from {cap}",
                "Retirer {label} de {cap}",
                label = it.label,
                cap = w.cap
            );
            let xr = ui
                .interact(x_rect, id.with("x"), Sense::click())
                .on_hover_text(&remove_tip);
            if xr.hovered() {
                ui.painter().rect_filled(x_rect, CornerRadius::same(4), t.pressed);
            }
            icons::paint(ui.painter(), x_rect.shrink(4.0), Icon::Close, t.text_dim, false);
            xr.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &remove_tip));
            if xr.clicked() {
                let mut p = json!({"page": w.sel.page, "visual": w.sel.visual, "role": it.role});
                target(&mut p);
                act = Some(("visual.unbind", p));
            }
        }
        if column {
            let numeric = numeric_column(w.model, it.table.as_deref(), it.name.as_deref());
            let current = aggregation_text(it.function.as_deref(), l);
            let st = w.edit.clone().and_then(|()| w.agg.clone());
            let enabled = st.is_ok();
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(agg_rect));
            child.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            let r = child.add_enabled_ui(enabled, |ui| {
                let mb = ui.menu_button(egui::RichText::new(clip(current, 18)).size(11.0), |ui| {
                    ui.set_min_width(170.0);
                    for (code, en, fr, numbers) in AGGREGATIONS {
                        if *code == "none" && w.role.kind == RoleKind::Measure {
                            continue;
                        }
                        let on = it
                            .function
                            .as_deref()
                            .unwrap_or("none")
                            .eq_ignore_ascii_case(code);
                        // a total the visual already has stays; another is a measure's
                        let own = on || *code == "none" || !measures_only(w.model);
                        let ok = own && (!*numbers || numeric);
                        let r = ui.add_enabled(ok, egui::Button::selectable(on, l.t(en, fr)));
                        let why = if own {
                            l.t(
                                "the column holds no numbers",
                                "la colonne ne contient pas de nombres",
                            )
                        } else {
                            no_implicit(l)
                        };
                        if reason(r, l, &need(Ok(()), ok, why)).clicked() && !on {
                            let mut p = json!({"page": w.sel.page, "visual": w.sel.visual, "role": it.role,
                                               "aggregation": code});
                            target(&mut p);
                            act = Some(("visual.set_aggregation", p));
                        }
                    }
                });
                let label = crate::tr!(l, "Summarize {label}", "Synthétiser {label}", label = it.label);
                mb.response
                    .widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, enabled, &label));
            });
            reason(r.response, l, &st);
        }
    }
    // the empty slot / the end of the well
    // the same height while dragging: the wells never move under the pointer
    let slot_h = if w.items.is_empty() { ROW_H } else { 2.0 };
    let (slot, _) = ui.allocate_exact_size(vec2(ui.available_width(), slot_h), Sense::hover());
    let well_rect = Rect::from_min_max(pos2(slot.min.x, top), slot.max);
    let can_take = match w.payload {
        Some(Drag::Field(f)) if f.measures_only && !f.measure && w.role.kind == RoleKind::Measure => false,
        Some(Drag::Field(f)) => w.edit.is_ok() && (!f.measure || w.role.kind != RoleKind::Grouping),
        Some(Drag::Bound(b)) => {
            w.edit.is_ok()
                && b.visual == w.sel.visual
                && !(w.role.kind == RoleKind::Grouping
                    && b.field.as_deref().is_some_and(|f| f.starts_with('[')))
        }
        Some(Drag::Hierarchy(_)) => w.edit.is_ok() && w.role.kind != RoleKind::Measure,
        None => false,
    };
    let hovered = can_take && ui.rect_contains_pointer(well_rect);
    let full = w.role.max.is_some_and(|m| w.items.len() >= m);
    let slot_text = if w.items.is_empty() {
        l.t("Add data fields here", "Ajoutez des champs ici")
    } else if full {
        ""
    } else {
        l.t("Drop to add", "Déposer pour ajouter")
    };
    if w.items.is_empty() {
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
        ui.painter().text(
            pos2(slot.min.x + 8.0, slot.center().y),
            Align2::LEFT_CENTER,
            slot_text,
            theme::font(11.0),
            t.text_faint,
        );
    }
    if can_take {
        // the drop target: an outline around the well, the insertion line where it would go
        let outline = if hovered { t.ring } else { t.accent_soft };
        ui.painter().rect_stroke(
            well_rect.expand(2.0),
            CornerRadius::same(5),
            Stroke::new(if hovered { 2.0 } else { 1.0 }, outline),
            StrokeKind::Outside,
        );
    }
    if hovered && let Some(pos) = pointer(ui) {
        // a field of this well only changes places there; any other takes the place of one when it is full
        let own = matches!(w.payload, Some(Drag::Bound(b)) if b.role.eq_ignore_ascii_case(&w.role.name));
        let under = rows.iter().take_while(|r| r.max.y < pos.y).count();
        let (slot_i, leaves) = match rows.get(under).or(rows.last()) {
            Some(r) if full && !own => (under.min(rows.len().saturating_sub(1)), Some(*r)),
            _ => (rows.iter().filter(|r| r.center().y < pos.y).count(), None),
        };
        if let Some(r) = leaves {
            ui.painter().rect_stroke(
                r,
                CornerRadius::same(4),
                Stroke::new(2.0, t.ring),
                StrokeKind::Inside,
            );
            ui.painter()
                .hline(r.shrink(6.0).x_range(), r.center().y, Stroke::new(1.5, t.ring));
        } else {
            let y = rows
                .get(slot_i)
                .map_or_else(|| rows.last().map_or(slot.min.y, |r| r.max.y), |r| r.min.y);
            ui.painter().line_segment(
                [pos2(well_rect.min.x, y), pos2(well_rect.max.x, y)],
                Stroke::new(2.0, t.ring),
            );
        }
        if released(ui)
            && let Some(d) = DragAndDrop::take_payload::<Drag>(ui.ctx())
        {
            act = drop_on_well(w, &d, slot_i);
        }
    }
    act
}

/// A well field's Move up and Move down (the field at `index` of `len`), greyed at the well's
/// ends; returns the position it moves to (`visual.move_field`'s `to_index`).
fn move_items(ui: &mut Ui, l: Lang, index: usize, len: usize) -> Option<usize> {
    let up = index.checked_sub(1);
    let down = index.checked_add(1).filter(|d| *d < len);
    let mut to = None;
    let r = ui.add_enabled(up.is_some(), egui::Button::new(l.t("Move up", "Monter")));
    let why = l.t("already the first field", "déjà le premier champ");
    if reason(r, l, &need(Ok(()), up.is_some(), why)).clicked() {
        to = up;
        ui.close();
    }
    let r = ui.add_enabled(down.is_some(), egui::Button::new(l.t("Move down", "Descendre")));
    let why = l.t("already the last field", "déjà le dernier champ");
    if reason(r, l, &need(Ok(()), down.is_some(), why)).clicked() {
        to = down;
        ui.close();
    }
    to
}

/// The command a drop on well `w` at position `slot` runs: on a full one, what is dropped takes the place of the
/// field there (the engine knows when a well has no room, a legend beside two values included).
fn drop_on_well(w: &Well<'_>, d: &Drag, slot: usize) -> Option<(&'static str, Value)> {
    match d {
        Drag::Field(f) => {
            let text = text_for_role(w.role, f);
            Some((
                "visual.bind",
                json!({"page": w.sel.page, "visual": w.sel.visual, "role": w.role.name, "field": text,
                       "index": slot.min(w.items.len()), "replace": true}),
            ))
        }
        Drag::Bound(b) => {
            let same = b.role.eq_ignore_ascii_case(&w.role.name);
            // the engine takes the field out first: a later slot of its own role moves up one
            let to = if same && slot > b.index { slot - 1 } else { slot };
            if same && to == b.index {
                return None;
            }
            let mut p = json!({"page": b.page, "visual": b.visual, "role": b.role,
                               "to_role": w.role.name, "to_index": to, "replace": true});
            match &b.field {
                Some(f) => p["field"] = json!(f),
                None => p["index"] = json!(b.index),
            }
            Some(("visual.move_field", p))
        }
        Drag::Hierarchy(h) => Some((
            "visual.bind_hierarchy",
            json!({"page": w.sel.page, "visual": w.sel.visual, "role": w.role.name, "hierarchy": h.name,
                   "table": h.table, "index": slot.min(w.items.len()), "replace": true}),
        )),
    }
}

// ----- the canvas and the end of the frame -----

/// The page's drop target (called with the page's response): a field dragged over a visual
/// outlines it; dropped, it is bound to that visual's default role and the visual is selected.
pub fn canvas(app: &mut App, ui: &Ui, resp: &egui::Response, rect: Rect, zoom: f32) {
    let Some(d) = dragging(ui.ctx()).filter(|d| !matches!(d, Drag::Bound(_))) else {
        return;
    };
    if ribbon::state(app, "visual.bind").is_err() || !resp.contains_pointer() {
        return;
    }
    let Some(pos) = pointer(ui) else { return };
    let (x, y) = ((pos.x - rect.min.x) / zoom, (pos.y - rect.min.y) / zoom);
    let t = Tokens::of(app.prefs.theme);
    let Some(sel) = crate::menus::visual_at(app, x, y) else {
        // an empty part of the page: what is dropped makes a new visual there
        let made = match d {
            Drag::Field(f) => new_visual_for(&f),
            Drag::Hierarchy(h) => new_visual_for_hierarchy(&h),
            Drag::Bound(_) => return,
        };
        if ribbon::state(app, "visual.add").is_err() {
            return;
        }
        let (w, h) = NEW_SIZE;
        ui.painter().rect_stroke(
            Rect::from_min_size(pos, vec2(w, h) * zoom).intersect(rect),
            CornerRadius::same(2),
            Stroke::new(1.5, t.ring),
            StrokeKind::Outside,
        );
        if released(ui) && DragAndDrop::take_payload::<Drag>(ui.ctx()).is_some() {
            new_visual(app, made, Some((x, y)));
        }
        return;
    };
    let Some(v) = visual_value(app, &sel) else { return };
    let f = match d {
        Drag::Field(f) => f,
        Drag::Hierarchy(h) => {
            let n = |k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let r = Rect::from_min_size(
                rect.min + vec2(n("x"), n("y")) * zoom,
                vec2(n("width"), n("height")) * zoom,
            );
            ui.painter().rect_stroke(
                r.intersect(rect),
                CornerRadius::same(2),
                Stroke::new(2.0, t.ring),
                StrokeKind::Outside,
            );
            if released(ui) && DragAndDrop::take_payload::<Drag>(ui.ctx()).is_some() {
                app.cmd.visual = Some(sel.clone());
                // the first role that takes columns
                match roles_of(&v).into_iter().find(|r| r.kind != RoleKind::Measure) {
                    Some(role) => {
                        exec(
                            app,
                            "visual.bind_hierarchy",
                            json!({"page": sel.page, "visual": sel.visual, "role": role.name,
                                   "hierarchy": h.name, "table": h.table, "replace": true}),
                        );
                    }
                    None => {
                        app.status = app
                            .lang
                            .t(
                                "This visual takes no hierarchy: drop it on a well.",
                                "Ce visuel ne prend pas de hiérarchie : déposez-la dans un emplacement.",
                            )
                            .to_string();
                    }
                }
            }
            return;
        }
        Drag::Bound(_) => return,
    };
    let n = |k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let r = Rect::from_min_size(
        rect.min + vec2(n("x"), n("y")) * zoom,
        vec2(n("width"), n("height")) * zoom,
    );
    ui.painter().rect_stroke(
        r.intersect(rect),
        CornerRadius::same(2),
        Stroke::new(2.0, t.ring),
        StrokeKind::Outside,
    );
    if released(ui) && DragAndDrop::take_payload::<Drag>(ui.ctx()).is_some() {
        app.cmd.visual = Some(sel.clone());
        bind_default(app, &sel, &v, &f);
    }
}

/// The size of a visual made from a field (report pixels).
pub const NEW_SIZE: (f32, f32) = (400.0, 300.0);

/// The visual Desktop makes from one field, with nothing selected (Microsoft Learn, "Add
/// visuals to a report"; black-box checks): a measure or a summarized number column → a
/// clustered column chart with it as its value, a geography column → a map with it as its
/// location, any other column → a table. Returns (visual type, the item of `visual.add`'s `fields`).
pub fn new_visual_for(f: &Field) -> (&'static str, Value) {
    let of = |ty, role: &str, text: &str| (ty, json!({"role": role, "field": text}));
    if f.measure {
        return of("clusteredColumnChart", "Y", &f.text);
    }
    if let Some(function) = summarized(f) {
        return of("clusteredColumnChart", "Y", &format!("{function}({})", f.text));
    }
    let geo = f.category.as_deref().is_some_and(|c| {
        matches!(
            c.to_ascii_lowercase().as_str(),
            "city"
                | "country"
                | "stateorprovince"
                | "county"
                | "continent"
                | "postalcode"
                | "place"
                | "address"
        )
    });
    if geo {
        return of("map", "Category", &f.text);
    }
    of("tableEx", "Values", &f.text)
}

/// The visual made from a whole hierarchy: a table with one column per level, as a text column makes a table.
fn new_visual_for_hierarchy(h: &Hier) -> (&'static str, Value) {
    (
        "tableEx",
        json!({"role": "Values", "hierarchy": h.name, "table": h.table}),
    )
}

/// Where a new visual goes on page `page` (a snapshot page) when no point is given, and its size: the first free
/// spot of a 20-pixel grid; on a page with no room for it, a smaller one, down to half; on a full page, the spot
/// where it covers the least of the others.
pub fn free_place(page: &Value, w: f32, h: f32) -> Rect {
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0) as f32;
    let (pw, ph) = (n(page, "width").max(w + 40.0), n(page, "height").max(h + 40.0));
    let rects: Vec<Rect> = arr(page.get("visuals"))
        .iter()
        .take(2000)
        .map(|v| Rect::from_min_size(pos2(n(v, "x"), n(v, "y")), vec2(n(v, "width"), n(v, "height"))))
        .collect();
    let covered = |r: Rect| {
        let over = rects
            .iter()
            .map(|o| o.intersect(r))
            .filter(|o| o.width() > 0.0 && o.height() > 0.0);
        over.map(|o| o.width() * o.height()).sum::<f32>()
    };
    let mut least = (f32::INFINITY, Rect::from_min_size(pos2(20.0, 20.0), vec2(w, h)));
    for part in [1.0, 0.8, 0.65, 0.5] {
        let size = vec2((w * part).round(), (h * part).round());
        let mut y = 20.0;
        while y + size.y <= ph - 20.0 + 0.5 {
            let mut x = 20.0;
            while x + size.x <= pw - 20.0 + 0.5 {
                let r = Rect::from_min_size(pos2(x, y), size);
                if !rects.iter().any(|o| o.intersects(r)) {
                    return r;
                }
                if part == 1.0 {
                    let over = covered(r);
                    if over < least.0 {
                        least = (over, r);
                    }
                }
                x += 20.0;
            }
            y += 20.0;
        }
    }
    least.1
}

/// Makes a new visual, its type and field as [`new_visual_for`] gives them, on the page shown, at `at` (report pixels) or the first free spot; it is selected once made.
fn new_visual(app: &mut App, (ty, field): (&str, Value), at: Option<(f32, f32)>) {
    if let Err(why) = ribbon::state(app, "visual.add") {
        app.status = crate::tr!(app.lang, "Unavailable: {why}", "Indisponible : {why}", why);
        return;
    }
    let Some(page) = app.loaded.as_ref().and_then(|l| {
        l.snap
            .pointer(&format!("/report/pages/{}", app.active_page()))
            .cloned()
    }) else {
        return;
    };
    let Some(name) = s(&page, "name") else { return };
    let (w, h) = NEW_SIZE;
    let r = match at {
        Some((x, y)) => Rect::from_min_size(pos2(x, y), vec2(w, h)),
        None => free_place(&page, w, h),
    };
    let p = json!({"page": name, "visual_type": ty, "x": r.min.x.round(), "y": r.min.y.round(),
                   "width": r.width(), "height": r.height(), "fields": [field]});
    app.run(
        Call {
            id: "visual.add",
            params: p,
        },
        Then::SelectVisual,
    );
}

/// The end of the frame, after every drop target: a well's field released anywhere else is
/// removed (`visual.unbind`); the dragged item follows the pointer.
pub fn finish(app: &mut App, ctx: &egui::Context) {
    let Some(d) = dragging(ctx) else { return };
    if ctx.input(|i| i.pointer.any_released()) {
        DragAndDrop::clear_payload(ctx);
        if let Drag::Bound(b) = d {
            let mut p = json!({"page": b.page, "visual": b.visual, "role": b.role});
            match &b.field {
                Some(f) => p["field"] = json!(f),
                None => p["index"] = json!(b.index),
            }
            exec(app, "visual.unbind", p);
        } else if let Drag::Field(f) = d
            && f.measures_only
            && !f.measure
            && keyboard::over_pane(app, ctx, keyboard::Region::Build)
        {
            // a well of values left it: say why
            app.status = no_implicit(app.lang).to_string();
        }
        return;
    }
    let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let t = Tokens::of(app.prefs.theme);
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        Id::unique("bicraft-drag-chip"),
    ));
    let text = clip(d.label(), 40);
    let galley = painter.layout_no_wrap(text, theme::font(12.0), t.text);
    let r = Rect::from_min_size(pos + vec2(12.0, 10.0), galley.size() + vec2(16.0, 8.0));
    painter.rect_filled(r, CornerRadius::same(4), t.card);
    painter.rect_stroke(
        r,
        CornerRadius::same(4),
        Stroke::new(1.0, t.ring),
        StrokeKind::Inside,
    );
    painter.galley(r.min + vec2(8.0, 4.0), galley, t.text);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn role(name: &str, kind: RoleKind, max: Option<usize>) -> Role {
        Role {
            label: None,
            description: None,
            name: name.into(),
            kind,
            max,
        }
    }

    fn column(name: &str, numeric: bool, summarize: Option<&str>) -> Field {
        Field {
            text: column_text("Sales", name),
            table: "Sales".into(),
            name: name.into(),
            measure: false,
            numeric,
            summarize: summarize.map(str::to_string),
            category: None,
            measures_only: false,
            of_report: false,
        }
    }

    fn measure(name: &str) -> Field {
        Field {
            text: measure_text(name),
            table: "Sales".into(),
            name: name.into(),
            measure: true,
            numeric: true,
            summarize: None,
            category: None,
            measures_only: false,
            of_report: false,
        }
    }

    /// In a model that discourages implicit measures, a number column groups or lists its values and never
    /// takes a total; a measure goes where it went.
    #[test]
    fn a_column_takes_no_total_where_implicit_measures_are_discouraged() {
        let of = |f: Field| Field {
            measures_only: true,
            ..f
        };
        let amount = of(column("Amount", true, Some("sum")));
        let chart = [
            role("Category", RoleKind::Grouping, None),
            role("Y", RoleKind::Measure, None),
        ];
        let none: Vec<(String, String)> = Vec::new();
        assert_eq!(
            default_target(&chart, &none, &amount),
            Some(("Category".into(), "Sales[Amount]".into()))
        );
        assert_eq!(
            default_target(&chart, &none, &of(measure("Total"))),
            Some(("Y".into(), "[Total]".into()))
        );
        let card = [role("Values", RoleKind::Measure, Some(1))];
        assert_eq!(default_target(&card, &none, &amount), None);
        assert_eq!(
            default_target(&card, &none, &of(column("City", false, None))),
            None
        );
        assert_eq!(new_visual_for(&amount).0, "tableEx");
        assert_eq!(new_visual_for(&amount).1["field"], "Sales[Amount]");
    }

    /// Desktop's default wells: a column chart takes a text column on its axis and a number in
    /// its values (summarized); a card takes one value; a full visual takes nothing.
    #[test]
    fn the_default_role_follows_the_field_and_the_room() {
        let chart = [
            role("Category", RoleKind::Grouping, None),
            role("Y", RoleKind::Measure, None),
            role("Series", RoleKind::Grouping, Some(1)),
            role("Tooltips", RoleKind::Measure, None),
        ];
        let none: Vec<(String, String)> = Vec::new();
        assert_eq!(
            default_target(&chart, &none, &column("Category", false, None)),
            Some(("Category".into(), "Sales[Category]".into()))
        );
        assert_eq!(
            default_target(&chart, &none, &column("Amount", true, None)),
            Some(("Y".into(), "Sum(Sales[Amount])".into()))
        );
        assert_eq!(
            default_target(&chart, &none, &column("Amount", true, Some("average"))),
            Some(("Y".into(), "Avg(Sales[Amount])".into()))
        );
        assert_eq!(
            default_target(&chart, &none, &column("Year", true, Some("none"))),
            Some(("Category".into(), "Sales[Year]".into()))
        );
        assert_eq!(
            default_target(&chart, &none, &measure("Total")),
            Some(("Y".into(), "[Total]".into()))
        );
        // already in Y: the next value role
        let bound = vec![("Y".to_string(), "[Total]".to_string())];
        assert_eq!(
            default_target(&chart, &bound, &measure("Total")),
            Some(("Tooltips".into(), "[Total]".into()))
        );
        let card = [role("Values", RoleKind::Measure, Some(1))];
        assert_eq!(
            default_target(&card, &none, &column("Category", false, None)),
            Some(("Values".into(), "Count(Sales[Category])".into()))
        );
        let full = vec![("Values".to_string(), "[Total]".to_string())];
        assert_eq!(default_target(&card, &full, &measure("Other")), None);
        let slicer = [role("Values", RoleKind::Grouping, None)];
        assert_eq!(default_target(&slicer, &none, &measure("Total")), None);
        assert_eq!(default_target(&[], &none, &measure("Total")), None);
    }

    #[test]
    fn field_texts_are_what_the_engine_reads() {
        assert_eq!(column_text("Sales", "Amount"), "Sales[Amount]");
        assert_eq!(column_text("Date Table", "Year"), "'Date Table'[Year]");
        assert_eq!(column_text("O'Brien", "a]b"), "'O''Brien'[a]]b]");
        assert_eq!(measure_text("x]y"), "[x]]y]");
    }

    #[test]
    fn display_folders_nest_and_sort() {
        let t = json!({"name": "Sales", "columns": [
            {"name": "b", "data_type": "string"},
            {"name": "a", "data_type": "double", "display_folder": "Money\\Raw"},
            {"name": "h", "data_type": "string", "hidden": true}],
            "measures": [{"name": "Total", "display_folder": "Money"}],
            "hierarchy_levels": [{"name": "H", "levels": [{"name": "L", "column": "b"}]}]});
        let tree = table_tree(&t, &[], false, false);
        let names: Vec<(u8, String)> = tree.iter().map(Node::sort_key).collect();
        assert_eq!(
            names,
            vec![(0, "money".into()), (1, "b".into()), (1, "h".into())],
            "the folder first, the hidden column left out"
        );
        let Some(Node::Folder(_, kids)) = tree.first() else {
            panic!()
        };
        assert!(matches!(kids.first(), Some(Node::Folder(n, _)) if n == "Raw"));
        assert!(tree.iter().any(|n| n.matches("total")));
        assert_eq!(table_tree(&t, &[], true, false).len(), 4);
        // hostile input: nothing breaks
        for bad in [
            json!(null),
            json!({"columns": 3}),
            json!({"name": 1, "hierarchy_levels": [{}]}),
        ] {
            let _ = table_tree(&bad, &[], true, false);
        }
    }

    #[test]
    fn captions_name_the_wells_by_type() {
        let l = Lang::En;
        assert_eq!(caption("clusteredColumnChart", "Category", l), "X-axis");
        assert_eq!(caption("clusteredBarChart", "Category", l), "Y-axis");
        assert_eq!(caption("pieChart", "Series", l), "Details");
        assert_eq!(caption("tableEx", "Values", l), "Columns");
        assert_eq!(caption("pivotTable", "Rows", l), "Rows");
        assert_eq!(caption("lineChart", "Rows", l), "Small multiples");
        assert_eq!(caption("myVisual", "Weird", l), "Weird");
        assert_eq!(caption("card", "Values", Lang::Fr), "Champs");
    }

    #[test]
    fn a_drop_on_a_well_is_the_right_command() {
        let sel = VisualSel {
            page: "p".into(),
            visual: "v".into(),
        };
        let y = role("Y", RoleKind::Measure, None);
        let a = Item {
            role: "Y".into(),
            kind: "measure".into(),
            table: Some("Sales".into()),
            name: Some("Total".into()),
            function: None,
            text: "[Total]".into(),
            label: "Total".into(),
            display_name: None,
            show_as: None,
            show_all: false,
            spark: None,
        };
        let b = Item {
            text: "[Other]".into(),
            label: "Other".into(),
            ..a.clone()
        };
        let items = [&a, &b];
        let ok = Ok(());
        let w = Well {
            sel: &sel,
            role: &y,
            cap: "Y-axis",
            items: &items,
            edit: &ok,
            agg: &ok,
            payload: None,
            model: None,
            vtype: "clusteredColumnChart",
            wells: &[],
            lang: Lang::En,
        };
        let bound = |index: usize| {
            Drag::Bound(Bound {
                page: "p".into(),
                visual: "v".into(),
                role: "Y".into(),
                index,
                field: Some(if index == 0 { "[Total]" } else { "[Other]" }.into()),
                label: String::new(),
            })
        };
        // the first one dropped after the second: to_index 1 once it is taken out
        let (id, p) = drop_on_well(&w, &bound(0), 2).unwrap();
        assert_eq!(id, "visual.move_field");
        assert_eq!(p["to_index"], 1);
        assert_eq!(p["field"], "[Total]");
        // dropped where it is: nothing
        assert!(drop_on_well(&w, &bound(0), 0).is_none());
        assert!(drop_on_well(&w, &bound(0), 1).is_none());
        let (id, p) = drop_on_well(&w, &Drag::Field(column("Amount", true, None)), 1).unwrap();
        assert_eq!(id, "visual.bind");
        assert_eq!(p["field"], "Sum(Sales[Amount])");
        assert_eq!((&p["index"], &p["replace"]), (&json!(1), &json!(true)));
    }
}
