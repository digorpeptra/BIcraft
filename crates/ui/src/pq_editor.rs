//! Home › Transform data (ROADMAP M11 lot 12; Power BI Desktop's Power Query editor): a window
//! with the model's queries (`query.list`), the selected query's applied steps
//! (`query.steps`), a preview of the query at the selected step (`query.preview {step}`), the
//! formula bar with that step's M, and a ribbon of transforms that each add one step
//! (`query.apply_step`). Steps are renamed and changed (`query.edit_step`), removed
//! (`query.remove_step`, also Delete until end) or moved (`query.move_step`). The edits stay in
//! the window's drafts, as Desktop's stay in its editor, until Close & Apply writes the changed
//! queries back and reloads their tables (`query.apply`, one undo step). The Navigator's Transform data opens the window on the items picked as new
//! queries.
//!
//! The Advanced editor shows the selected query's whole M; Done checks it (`query.steps`) and
//! takes it as the draft only when it parses. Each preview column header has a type menu
//! (`change_type`) and a filter menu (sorts, text or number filters, and a list of the values
//! with check boxes, `filter_values`), read from the query at the step shown (`query.preview`,
//! the first 1000 rows, as the menu's list may be incomplete). The queries list makes new
//! blank queries, duplicates and references (`query.new`), renames a query with the drafts that
//! read it (`query.rename`) and deletes one after a confirmation, all in the drafts: Close &
//! Apply renames and deletes in the model in the same undo step (`query.apply {renamed,
//! removed}`). Closing with changes asks first. Its menu also moves a query up or down among its
//! group's queries, opens its Properties (name, description, Enable load, Include in report
//! refresh) and pastes a query (Ctrl+V in the list: `query.new` with the text); Close & Apply
//! writes the order and the descriptions (`query.apply {order, descriptions}`). A step's
//! Properties write its description, the `//` lines above it (`query.edit_step {description}`).
//!
//! The View tab's data profiling (`query.profile`): Column quality and Column distribution under
//! each column header, Column profile (the first picked column's statistics and value
//! distribution) in a bottom pane, over the top 1000 rows or the entire data set.
//!
//! Every button runs an engine command by id; only the window's state (drafts, the step and
//! columns picked, the open form) is the UI's.

use std::collections::BTreeSet;

use bicraft_locale::collation::TextOrder;
use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::get_data::Preview;
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::m_box::{self, MAssist};
use crate::pq_forms;
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

pub const LIST: &str = "query.list";
pub const STEPS: &str = "query.steps";
pub const APPLY_STEP: &str = "query.apply_step";
pub const EDIT_STEP: &str = "query.edit_step";
pub const REMOVE_STEP: &str = "query.remove_step";
/// A step's Move up and Move down.
pub const MOVE_STEP: &str = "query.move_step";
pub const APPLY: &str = "query.apply";
pub const PREVIEW: &str = "query.preview";
pub const NEW: &str = "query.new";
/// A step's Extract previous.
pub const EXTRACT: &str = "query.extract_previous";
/// A query's Convert to parameter and Convert to query.
pub const CONVERT: &str = "query.convert_parameter";
/// A query's Create function.
pub const CREATE_FUNCTION: &str = "query.create_function";
pub const RENAME: &str = "query.rename";
pub const FOLDING: &str = "query.folding";
pub const NATIVE: &str = "query.native";
pub const DIAGNOSE: &str = "query.diagnose";
pub const PROFILE: &str = "query.profile";
/// View › Step changes: the step shown against the one before it (G121).
pub const STEP_DIFF: &str = "query.step_diff";
/// Home › Export results (Desktop's Output data).
pub const EXPORT: &str = "query.export";
/// The id of Export results' answer ([`Then::Output`]).
pub const EXPORT_OUTPUT: &str = "pq_export";
/// Format: the Advanced editor's text or the step's formula laid out (`m.format`).
pub const FORMAT: &str = "m.format";
/// Query groups and Enable load, applied to the model at once.
pub const GROUP_ADD: &str = "query_group.add";
pub const GROUP_RENAME: &str = "query_group.rename";
pub const GROUP_REMOVE: &str = "query_group.remove";
pub const GROUP_ORDER: &str = "query_group.order";
/// Expand's list of the nested columns, read from the data.
pub const EXPAND_COLUMNS: &str = "query.expand_columns";
pub const DETECT_TYPES: &str = "query.detect_types";
pub const SET_GROUP: &str = "query.set_group";
/// Move up and Move down of a query (Close & Apply writes the order, `query.apply` `order`).
pub const QUERY_MOVE: &str = "query.move";
pub const SET_LOAD: &str = "query.set_load";
/// Include in report refresh.
pub const SET_REFRESH: &str = "query.set_refresh";
/// The commands the window runs (the coverage test reads it).
pub const COMMANDS: &[&str] = &[
    LIST,
    STEPS,
    APPLY_STEP,
    EDIT_STEP,
    REMOVE_STEP,
    MOVE_STEP,
    APPLY,
    PREVIEW,
    NEW,
    EXTRACT,
    CONVERT,
    CREATE_FUNCTION,
    RENAME,
    FOLDING,
    NATIVE,
    DIAGNOSE,
    PROFILE,
    STEP_DIFF,
    EXPORT,
    FORMAT,
    GROUP_ADD,
    GROUP_RENAME,
    GROUP_REMOVE,
    GROUP_ORDER,
    SET_GROUP,
    QUERY_MOVE,
    SET_LOAD,
    SET_REFRESH,
    EXPAND_COLUMNS,
    DETECT_TYPES,
    crate::pq_deps::DEPENDENCIES,
    pq_forms::EXAMPLES,
    crate::pq_combine::COMBINE,
    pq_forms::FUNCTIONS,
    pq_forms::DIAGNOSTICS,
    pq_forms::DIAGNOSTICS_START,
    pq_forms::DIAGNOSTICS_STOP,
];
/// Rows a preview shows.
pub const PREVIEW_ROWS: usize = 100;
/// Rows a filter menu's value list reads.
pub const VALUE_ROWS: usize = 1000;
/// Longest text drawn in a preview cell (characters).
const MAX_CELL: usize = 60;
/// Most queries listed.
const MAX_QUERIES: usize = 2000;

/// One step of the selected query.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRow {
    pub name: String,
    pub expression: String,
    pub function: Option<String>,
    /// The `{kind, …}` that wrote the step, when its M reads back (`query.steps`): the step
    /// settings gear opens its form.
    pub settings: Option<Value>,
    /// The step those settings read (`query.steps`' `input`): where the gear's form reads the
    /// columns or values it offers.
    pub input: Option<String>,
    /// Whether Move up and Move down take it there (`query.steps`'s `move_up`, `move_down`).
    pub move_up: bool,
    pub move_down: bool,
    /// Its description (Properties: the `//` lines above it), shown as its tooltip.
    pub description: Option<String>,
}

/// One query of the window.
#[derive(Debug, Clone, PartialEq)]
pub struct Query {
    pub name: String,
    /// `table`, `query` (a shared expression) or `new` (from the Navigator, not loaded yet).
    pub source: String,
    /// The model's text (none for a new query).
    pub original: Option<String>,
    /// The window's text.
    pub draft: String,
    pub steps: Option<Vec<StepRow>>,
    pub parameter: bool,
    /// Its name in the model (none for a new query): Close & Apply renames it when it differs.
    pub model_name: Option<String>,
    /// The connector families it calls (`query.steps`), passed as `allow_connectors`.
    pub connectors: Vec<String>,
    /// Its steps' folding indicators (`query.folding`; none while read).
    pub folding: Option<Result<Vec<Fold>, String>>,
    /// Its query group (`query.list` `group`; a nested group is `ParentChild`), as the window
    /// has it: Close & Apply moves it.
    pub group: Option<String>,
    /// Enable load: whether it loads into the model as a table (`query.list` `load`), as the
    /// window has it: Close & Apply turns it on or off.
    pub load: bool,
    /// Its group and Enable load in the model (a new query: none, loaded).
    pub model_group: Option<String>,
    pub model_load: bool,
    /// Include in report refresh (`query.list` `include_in_refresh`), as the window has it:
    /// Close & Apply turns it on or off.
    pub include: bool,
    /// Include in report refresh in the model (a new query: on).
    pub model_include: bool,
    /// Its description (Properties; `query.list` `description`), as the window has it: Close &
    /// Apply writes it (`query.apply` `descriptions`).
    pub description: String,
    /// Its description in the model (a new query: none).
    pub model_description: String,
    /// The sample query a function made by Create function is tied to (`query.list`
    /// `function_of`; Close & Apply ties a new one, `query.apply` `function_of`).
    pub function_of: Option<String>,
    /// Whether it is a function query (`function_parameters`).
    pub function: bool,
}

/// Whether `query.list`'s and `query.steps`' `function_parameters` say a query is a function.
fn is_function(v: &Value) -> bool {
    v.get("function_parameters").is_some_and(Value::is_array)
}

/// One step's folding indicator.
#[derive(Debug, Clone, PartialEq)]
pub struct Fold {
    pub name: String,
    /// `folded`, `partial`, `not_folded` or `unknown`.
    pub folding: String,
    /// View native query shows a text.
    pub native: bool,
    pub reason: String,
}

/// Diagnose step: BIcraft's own time for the query at a step and the requests it sent.
#[derive(Debug, Clone, PartialEq)]
pub struct DiagView {
    pub step: String,
    /// The diagnosis, or why it failed; none while it runs.
    pub result: Option<Result<Diagnosis, String>>,
}

/// One step's diagnosis (`query.diagnose`).
#[derive(Debug, Clone, PartialEq)]
pub struct Diagnosis {
    pub elapsed_ms: u64,
    pub rows: Option<u64>,
    pub error: Option<String>,
    /// (kind, connector, rows, ms, text) of each source request.
    pub requests: Vec<(String, String, u64, u64, String)>,
}

/// View native query: a step's native query, read-only.
#[derive(Debug, Clone, PartialEq)]
pub struct NativeView {
    pub step: String,
    /// (the text, `sql` or `url`), or why there is none; none while read.
    pub text: Option<Result<(String, String), String>>,
}

/// Where a preview's M error starts (`query.preview {explain: true}` `error.context`, G124): the
/// step, the cell and the value it read, the step's M, and the cause BIcraft recognizes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ErrorContext {
    pub step: String,
    /// 0-based row and column of an error value in a cell.
    pub row: Option<u64>,
    pub column: Option<String>,
    /// The value the step read there, as text.
    pub value: Option<String>,
    pub expression: String,
    /// 1-based line of the step's M in the query.
    pub line: Option<u64>,
    /// `type_change`, `missing_column`, `missing_file`, `damaged_file`, `key_not_found`, or empty.
    pub kind: String,
    /// The type a type change wanted, the missing column or key, the path: as the cause has.
    pub what: Option<String>,
    /// The existing column closest to a missing one.
    pub closest: Option<String>,
}

impl ErrorContext {
    fn of(c: &Value) -> Option<ErrorContext> {
        let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
        let sug = c.get("suggestion").filter(|v| v.is_object());
        let kind = text(sug.and_then(|g| g.get("kind"))).unwrap_or_default();
        let what = match kind.as_str() {
            "type_change" => "type",
            "missing_column" => "column",
            "key_not_found" => "key",
            _ => "path",
        };
        Some(ErrorContext {
            step: text(c.get("step"))?,
            row: c.get("row").and_then(Value::as_u64),
            column: text(c.get("column")),
            value: match c.get("value") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(format!("\"{}\"", clip(s, MAX_CELL))),
                Some(v) => Some(clip(&v.to_string(), MAX_CELL)),
            },
            expression: text(c.get("expression")).unwrap_or_default(),
            line: c.pointer("/span/line").and_then(Value::as_u64),
            kind,
            what: text(sug.and_then(|g| g.get(what))),
            closest: text(sug.and_then(|g| g.get("closest"))),
        })
    }

    /// The suggested fix, in the UI's language; empty for a cause BIcraft does not recognize.
    fn fix(&self, l: Lang) -> String {
        let what = self.what.as_deref().unwrap_or("");
        let closest = self.closest.as_deref().map(|n| {
            crate::tr!(
                l,
                " The closest column is “{n}”.",
                " La colonne la plus proche est “{n}”.",
                n
            )
        });
        match self.kind.as_str() {
            "type_change" => crate::tr!(l, "The step changes the type of a column, but this value is not of type {what}. Correct it in the source, keep the column as text, or replace or remove the errors of this column after the step.", "L'étape change le type d'une colonne, mais cette valeur n'est pas de type {what}. Corrigez-la dans la source, gardez la colonne en texte, ou remplacez ou supprimez les erreurs de cette colonne après l'étape.", what = if what.is_empty() { "?" } else { what }),
            "missing_column" => crate::tr!(l, "No column “{what}” reaches this step: an earlier step or the source renamed or removed it.{closest}", "Aucune colonne “{what}” n'arrive à cette étape : une étape précédente ou la source l'a renommée ou supprimée.{closest}", what, closest = closest.unwrap_or_default()),
            "key_not_found" if !what.is_empty() => crate::tr!(l, "The record has no field “{what}”.{closest}", "L'enregistrement n'a pas de champ “{what}”.{closest}", what, closest = closest.unwrap_or_default()),
            "key_not_found" => l
                .t(
                    "No row matches the key this step looks up (a sheet, table or item name): check that it still exists in the source.",
                    "Aucune ligne ne correspond à la clé que cherche cette étape (un nom de feuille, de table ou d'élément) : vérifiez qu'elle existe encore dans la source."
                )
                .to_string(),
            "missing_file" => crate::tr!(l, "The file or folder “{what}” cannot be read: check that it exists and that the path is right, or change the source.", "Le fichier ou dossier “{what}” est illisible : vérifiez qu'il existe et que le chemin est juste, ou changez la source.", what),
            "damaged_file" => l
                .t(
                    "The file is damaged, cut short or of another kind than its name says: copy it again from where it comes, or write it again with the program that made it, then refresh.",
                    "Le fichier est abîmé, incomplet ou d'une autre sorte que son nom ne le dit : recopiez-le depuis son origine, ou réécrivez-le avec le programme qui l'a fait, puis actualisez."
                )
                .to_string(),
            _ => String::new(),
        }
    }
}

/// What a preview's M errors say: where one starts, and each column's error values.
type Explained = (Result<Preview, String>, Option<ErrorContext>, Vec<(String, u64)>);

/// A preview answer (`explain`): its rows with the error values they hold and where the first
/// one starts, or the M error that failed it and where that starts.
fn explained_preview(r: Result<Value, String>, l: Lang) -> Explained {
    match r {
        Ok(v) => match v.get("error").filter(|x| x.is_object()) {
            Some(err) => (
                Err(match s(err, "message") {
                    // (its button looks for the workspace in the engine's own words)
                    m if crate::large_results::too_large(&m) => clip(&m, 800),
                    m => clip(&crate::engine_words::said(l, &m), 800),
                }),
                err.get("context").and_then(ErrorContext::of),
                Vec::new(),
            ),
            None => {
                let errors = v.get("errors").and_then(Value::as_array);
                let counts = errors
                    .into_iter()
                    .flatten()
                    .map(|x| {
                        (
                            s(x, "column"),
                            x.get("count").and_then(Value::as_u64).unwrap_or(0),
                        )
                    })
                    .collect();
                let context = errors
                    .into_iter()
                    .flatten()
                    .find_map(|x| x.get("context").and_then(ErrorContext::of));
                (Ok(crate::get_data::preview_of(&v, PREVIEW_ROWS)), context, counts)
            }
        },
        Err(e) => (Err(e), None, Vec::new()),
    }
}

impl Query {
    /// Whether Close & Apply writes it.
    pub fn changed(&self) -> bool {
        self.original.as_deref() != Some(self.draft.as_str())
    }

    /// Whether Close & Apply renames it.
    pub fn renamed(&self) -> bool {
        self.model_name.as_ref().is_some_and(|m| m != &self.name)
    }

    /// Whether Close & Apply moves it to another group (or out of every group).
    pub fn regrouped(&self) -> bool {
        match (&self.group, &self.model_group) {
            (Some(a), Some(b)) => !a.eq_ignore_ascii_case(b),
            (a, b) => a.is_some() != b.is_some(),
        }
    }

    /// Whether Close & Apply turns its Enable load on or off.
    pub fn load_changed(&self) -> bool {
        self.load != self.model_load
    }

    /// Whether Close & Apply turns its Include in report refresh on or off.
    pub fn include_changed(&self) -> bool {
        self.include != self.model_include
    }

    /// Whether Close & Apply writes its description.
    pub fn description_changed(&self) -> bool {
        self.description.trim() != self.model_description.trim()
    }
}

/// A column's filter menu: its values with their check boxes.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterMenu {
    pub column: String,
    /// The column's data type (the preview's).
    pub ty: String,
    /// The distinct values of the first [`VALUE_ROWS`] rows, ticked or not (none while read).
    pub values: Option<Result<Vec<(Value, bool)>, String>>,
    /// More rows than were read: the list may be incomplete.
    pub incomplete: bool,
    pub search: String,
    /// A date/time column's M type (`date`, `datetime`), as `query.preview` gives it: its values
    /// are written as `#date` / `#datetime` literals.
    pub date_kind: Option<String>,
}

/// The editor ribbon's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTab {
    Home,
    Transform,
    AddColumn,
    View,
    /// The step tools: diagnose the step, view its native query (G127; the step's menu has them too).
    Tools,
}

/// One column's quality and distribution (`query.profile`).
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnProfile {
    pub name: String,
    /// Shares of valid, error and empty values (0 to 1).
    pub valid: f64,
    pub error: f64,
    pub empty: f64,
    pub distinct: u64,
    pub unique: u64,
    /// The most frequent values' counts, most frequent first (the small histogram).
    pub bars: Vec<u64>,
}

/// The data profile of the step shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub columns: Vec<ColumnProfile>,
    /// Rows profiled.
    pub rows: u64,
    /// The column profile (statistics and value distribution) of the column asked, as
    /// `query.profile` answered it.
    pub column: Option<Value>,
}

impl Profile {
    fn of(v: &Value) -> Self {
        let n = |x: &Value, k: &str| x.get(k).and_then(Value::as_u64).unwrap_or(0);
        let f = |x: &Value, k: &str| x.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let columns = v
            .get("columns")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|c| ColumnProfile {
                name: s(c, "name"),
                valid: f(c, "valid_share"),
                error: f(c, "error_share"),
                empty: f(c, "empty_share"),
                distinct: n(c, "distinct"),
                unique: n(c, "unique"),
                bars: c
                    .get("distribution")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|d| n(d, "count"))
                    .collect(),
            })
            .collect();
        Self {
            columns,
            rows: n(v, "rows"),
            column: v.get("column").filter(|c| !c.is_null()).cloned(),
        }
    }
}

/// What the window asks before it acts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Confirm {
    /// Delete query `n` (its index).
    Delete(usize),
    /// Close with changes not applied.
    Close,
    /// Leave the Advanced editor without its changes.
    DiscardAdvanced,
    /// The step shown gives a type to a column whose type is being changed: replace it there, or add a step that
    /// converts the converted values.
    ChangeType {
        /// The step asked for.
        step: Value,
        /// The settings of the step shown with the new types.
        merged: Value,
    },
}

/// A transform's values, asked in the window before its step is added.
#[derive(Debug, Clone, PartialEq)]
pub enum Form {
    Filter {
        column: String,
        op: usize,
        value: String,
    },
    Rename {
        column: String,
        new_name: String,
    },
    /// `culture`: the one the texts are written in (Using locale); none, the model's.
    ChangeType {
        ty: usize,
        culture: Option<String>,
    },
    Replace {
        find: String,
        replace: String,
    },
    /// Group by the picked columns; one new column per aggregation.
    Group {
        aggs: Vec<GroupAgg>,
    },
    Merge {
        other: String,
        key: String,
        other_key: String,
        join: usize,
    },
    Append {
        other: String,
    },
    Expand {
        column: String,
        /// The nested columns read from the data (`query.expand_columns`), each ticked or not;
        /// none while they are read.
        names: Option<Result<Vec<(String, bool)>, String>>,
        /// Use the original column name as prefix.
        prefix: bool,
        /// The values are records (`Table.ExpandRecordColumn`), not tables.
        record: bool,
        /// The column has more values than were read: the list may be incomplete.
        incomplete: bool,
    },
    Pivot {
        values: String,
        agg: usize,
    },
    Custom {
        name: String,
        formula: String,
        /// The data type: 0 none, then [`TYPES`] in order.
        ty: usize,
    },
    /// Choose columns (the gear on a `keep_columns` step): the columns of the step it reads,
    /// ticked or not (none while read), and the columns the step keeps, in its order.
    Choose {
        names: Option<Result<Vec<(String, bool)>, String>>,
        kept: Vec<String>,
    },
    /// A step `{kind, …}` whose remaining values the fields ask (`crate::pq_tabs`).
    Params {
        title: String,
        step: Value,
        fields: Vec<Field>,
    },
    /// Add column › Conditional column: if … then … else if … else.
    Conditional {
        name: String,
        rules: Vec<CondRule>,
        otherwise: Operand,
    },
    /// Add column › Column from examples.
    Examples(pq_forms::Examples),
    /// Add column › Invoke custom function.
    Invoke(pq_forms::Invoke),
    /// Home › Combine files.
    Combine(crate::pq_combine::Combine),
}

/// One new column of Group by (`op` indexes [`AGGS`]).
#[derive(Debug, Clone, PartialEq)]
pub struct GroupAgg {
    pub name: String,
    pub op: usize,
    pub column: String,
}

/// Group by as it opens: the rows counted.
fn group_form(l: Lang) -> Form {
    Form::Group {
        aggs: vec![GroupAgg {
            name: l.t("Count", "Nombre").into(),
            op: 0,
            column: String::new(),
        }],
    }
}

/// Whether aggregation `op` of [`AGGS`] reads a column (the others read whole rows).
fn reads_column(op: usize) -> bool {
    AGGS.get(op)
        .is_some_and(|a| !matches!(a.0, "count" | "count_distinct" | "all_rows"))
}

/// Whether another query of the window is a function (Invoke custom function has one to call).
pub fn has_function(e: &Editor) -> bool {
    let mut others = e
        .queries
        .iter()
        .enumerate()
        .filter(|(i, _)| Some(*i) != e.selected);
    others.any(|(_, q)| q.function)
}

/// One value a [`Form::Params`] asks, written as the step's `key`.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub key: &'static str,
    pub en: &'static str,
    pub fr: &'static str,
    pub kind: FieldKind,
    pub value: String,
}

/// How a [`Field`]'s text is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    /// A whole number, 0 or more.
    Count,
    /// A whole number.
    Int,
    Number,
    /// Whole numbers going up, separated by commas ([`crate::pq_columns::positions`]).
    Positions,
    /// A value of the first picked column's type ([`typed_value`]).
    Value,
    /// One of these: (command value, English, French). `true` and `false` are sent as such.
    Choice(&'static [(&'static str, &'static str, &'static str)]),
}

/// One rule of a conditional column (`op` indexes [`OPS`]).
#[derive(Debug, Clone, PartialEq)]
pub struct CondRule {
    pub column: String,
    pub op: usize,
    pub value: Operand,
    pub output: Operand,
}

/// A value typed, or the column chosen in its place: what a conditional column gives or compares with.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Operand {
    pub text: String,
    /// `text` is a column's name.
    pub column: bool,
}

impl Operand {
    /// As the step has it, the value read as type `ty`.
    fn json(&self, ty: &str) -> Value {
        match self.column {
            true => json!({"column": self.text}),
            false => typed_value(&self.text, ty),
        }
    }
}

/// The open window's state (pure view state).
#[derive(Debug, Clone, PartialEq)]
pub struct Editor {
    pub queries: Vec<Query>,
    /// The model's query groups (`query.list` `groups`), in model order.
    pub groups: Vec<String>,
    /// The group name field open (new group, rename group, move to a new group) and its text.
    pub group_edit: Option<(GroupEdit, String)>,
    /// The groups added, renamed and deleted in the window, in order (`query.apply` `groups`):
    /// held until Close & Apply, dropped when the window closes without applying.
    pub group_ops: Vec<Value>,
    pub selected: Option<usize>,
    /// The step shown (its name).
    pub step: Option<String>,
    /// The formula bar's text (the step's M).
    pub formula: String,
    pub preview: Option<Result<Preview, String>>,
    /// Where the preview's M error starts and what may fix it, with an `Err` preview.
    pub error_context: Option<ErrorContext>,
    /// The error values of the preview's rows (shown as null): each column and its count.
    pub error_counts: Vec<(String, u64)>,
    /// The preview's date and date/time columns and their `date_kind` (a cell's filters, #36).
    pub date_kinds: Vec<(String, String)>,
    /// Columns picked in the preview (header clicks), in click order.
    pub columns: Vec<String>,
    /// The column the preview scrolls to at the next frame (View › Go to column).
    pub go_to: Option<String>,
    pub form: Option<Form>,
    /// The step whose settings the open form changes (the gear), else the form adds a step.
    pub editing: Option<String>,
    /// The step being renamed and its new name.
    pub rename: Option<String>,
    /// The folder file functions may read (the Navigator's), else the session's.
    pub data_root: Option<String>,
    /// The folder of the report's files was asked for ([`crate::file_access`]).
    pub asked_files: bool,
    pub busy: bool,
    pub problem: Option<String>,
    /// What was copied last, said until another preview is shown.
    pub said: Option<String>,
    /// The View tab's switches of how the window looks (the preferences').
    pub look: crate::pq_columns::Look,
    /// Someone else changed a query while it was edited here, and the window said so: the next Close
    /// & Apply replaces theirs.
    pub clash: bool,
    /// Bumped by every run: older answers are dropped.
    pub generation: u64,
    /// New queries to add once the model's are listed (the Navigator's).
    pub pending: Vec<(String, String)>,
    /// The query to select once the model's are listed (Edit query on a table).
    pub focus: Option<String>,
    /// The Advanced editor's text, while open.
    pub advanced: Option<String>,
    /// The open column filter menu.
    pub filter: Option<FilterMenu>,
    /// The model's queries deleted in the window (their model names).
    pub removed: Vec<String>,
    /// The selected query's new name, while it is renamed.
    pub renaming: Option<String>,
    pub confirm: Option<Confirm>,
    /// View native query, while open.
    pub native: Option<NativeView>,
    /// Diagnose step, while open.
    pub diagnosis: Option<DiagView>,
    /// Query diagnostics over the session (Tools › Start diagnostics).
    pub recording: pq_forms::Recording,
    /// The ribbon tab shown.
    pub tab: EditorTab,
    /// View › Column quality, Column distribution and Column profile.
    pub quality: bool,
    pub distribution: bool,
    pub profile: bool,
    /// Profiling over the entire data set (else the top 1000 rows).
    pub full: bool,
    /// The step shown's profile, while a profiling view is on (none while read).
    pub profiled: Option<Result<Profile, String>>,
    /// View › Step changes: the step shown compared with the one before it (`query.step_diff`).
    pub step_diff: bool,
    /// Its answer for the step shown, while on (none while read).
    pub diffed: Option<Result<Value, String>>,
    /// View › Query dependencies, while open.
    pub deps: Option<crate::pq_deps::Deps>,
    /// The Advanced editor's and the formula bar's completion lists (M11.35).
    pub m_advanced: MAssist,
    pub m_formula: MAssist,
    /// The formula bar shows up to [`BAR_ROWS_OPEN`] lines (its chevron).
    pub formula_open: bool,
    /// A query was moved up or down: Close & Apply writes the list's order (`query.apply`
    /// `order`, as `query.move`).
    pub reordered: bool,
    /// A query's Properties, while open.
    pub props: Option<QueryProps>,
    /// A step's Properties, while open.
    pub step_props: Option<StepProps>,
    /// The queries menu's Paste: the shell's clipboard read, until it answers.
    pub paste_read: Option<crate::canvas::ClipSlot>,
    /// Whether the shell reads the system clipboard (the menu's Paste works; else Ctrl+V).
    pub clipboard: bool,
    /// The steps' previews already read (G221): a step shown again, or renamed, is not evaluated
    /// again.
    pub previews: crate::pq_cache::Previews,
    /// A step's preview is being read: the next one waits until it answers ([`Editor::queued`]),
    /// so a run of clicks or edits evaluates the step shown last, not each one in turn.
    pub reading: bool,
    /// The preview being read: its command's tag, its query and step. A newer step shown stops
    /// it (G221): it answers "cancelled", and the step shown last is read next.
    pub reading_call: Option<(u64, usize, String)>,
    /// The step shown changed while a preview was read: read it once that one answers.
    pub queued: bool,
    /// Home › Refresh preview was clicked: the next preview drops the step tables the session
    /// kept (`query.preview {refresh: true}`).
    pub refresh_kept: bool,
    /// The generation of the step edit that changes no evaluation (a step renamed): its answer
    /// carries the previews and folding indicators over to the new names.
    pub carry: Option<u64>,
    /// The rows of the formula being typed ([`crate::pq_live`]).
    pub live: crate::pq_live::Live,
}

/// A query's Properties: its name, description, Enable load and Include in report refresh, sent
/// on OK as the window's rename (`query.rename`) and Close & Apply's `descriptions`, `loads` and
/// `includes`.
#[derive(Debug, Clone, PartialEq)]
pub struct QueryProps {
    pub query: usize,
    pub name: String,
    pub description: String,
    pub load: bool,
    pub include: bool,
    /// The name field takes the focus once, when the dialog opens.
    pub focus: bool,
}

/// A step's Properties: its name and description, sent on OK by `query.edit_step` (`new_name`,
/// `description`).
#[derive(Debug, Clone, PartialEq)]
pub struct StepProps {
    pub step: String,
    pub name: String,
    pub description: String,
    /// The name field takes the focus once, when the dialog opens.
    pub focus: bool,
}

impl Editor {
    /// Whether a profiling view is on.
    pub fn profiling(&self) -> bool {
        self.quality || self.distribution || self.profile
    }

    /// A question, a form or an editor is open in the window: Escape is for it.
    fn asks(&self) -> bool {
        self.form.is_some()
            || self.advanced.is_some()
            || self.filter.is_some()
            || self.renaming.is_some()
            || self.rename.is_some()
            || self.group_edit.is_some()
            || self.confirm.is_some()
            || self.native.is_some()
            || self.diagnosis.is_some()
            || self.deps.is_some()
            || self.props.is_some()
            || self.step_props.is_some()
    }

    /// Whether Close & Apply would change the model.
    pub fn has_changes(&self) -> bool {
        !self.removed.is_empty()
            || !self.group_ops.is_empty()
            || self.reordered
            || self.queries.iter().any(|q| {
                q.changed()
                    || q.renamed()
                    || q.regrouped()
                    || q.load_changed()
                    || q.include_changed()
                    || q.description_changed()
            })
    }
}

/// What the group name field is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GroupEdit {
    /// New group (`query_group.add`).
    New,
    /// Rename this group (`query_group.rename`).
    Rename(String),
    /// Move query `n` to a new group (`query.set_group`).
    MoveNew(usize),
}

/// What an answer of the window's commands is for ([`Then::Pq`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    List(u64),
    Steps(u64, usize),
    /// The preview of (query, step), kept under its key (`preview_key`).
    Preview(u64, usize, String, Option<u64>),
    Edit(u64, usize),
    Apply(u64),
    /// The Advanced editor's text checked for query `n`.
    Advanced(u64, usize),
    /// A filter menu's values for (query, column), ticked as the step settings given (the gear on
    /// a value-list filter) else all.
    Values(u64, usize, String, Option<Value>),
    /// Choose columns' columns of the step it reads, for query `n` (the gear).
    ChooseNames(u64, usize),
    New(u64),
    /// A new query that is not loaded (Create function).
    NewUnloaded(u64),
    /// Query `n`'s steps before one extracted to a new query (Extract previous).
    Extract(u64, usize),
    /// The types Detect data type read.
    Detected(u64),
    /// Query `n` renamed to the name.
    Rename(u64, usize, String),
    /// Query `n`'s folding indicators.
    Folding(u64, usize),
    /// View native query of (query, step).
    Native(u64, usize, String),
    /// Diagnose step of (query, step).
    Diagnose(u64, usize, String),
    /// The query dependencies graph.
    Deps(u64),
    /// The profile of (query, step).
    Profile(u64, usize, String),
    /// Step changes of (query, step).
    StepDiff(u64, usize, String),
    /// The formatted text for the Advanced editor (`true`) or the formula bar.
    Format(u64, bool),
    /// The query with the formula being typed ([`crate::pq_live`]), question `n`.
    LiveText(u64),
    /// The rows of the formula being typed, question `n`.
    LiveRows(u64),
    /// Expand's nested columns of (query, column).
    ExpandNames(u64, usize, String),
    /// Column from examples' formula for query `n` and what was typed.
    Examples(u64, usize, Vec<String>),
    /// Combine files' example and queries, for query `n`.
    Combined(u64, usize),
    /// Function query `n` written anew from the sample it is tied to, which changed.
    Follow(u64, usize),
    /// Invoke custom function's function queries.
    Functions(u64),
    /// The session's query diagnostics; `true`: stopped, to be shown.
    Recording(bool),
}

/// The types of Change type: (command value, English, French).
pub const TYPES: [(&str, &str, &str); 12] = [
    ("text", "Text", "Texte"),
    ("whole", "Whole number", "Nombre entier"),
    ("decimal", "Decimal number", "Nombre décimal"),
    ("currency", "Fixed decimal number", "Nombre décimal fixe"),
    ("percentage", "Percentage", "Pourcentage"),
    ("date", "Date", "Date"),
    ("datetime", "Date/Time", "Date/Heure"),
    ("datetimezone", "Date/Time/Zone", "Date/Heure/Fuseau"),
    ("time", "Time", "Heure"),
    ("duration", "Duration", "Durée"),
    ("logical", "True/False", "Vrai/Faux"),
    ("any", "Any", "Quelconque"),
];

/// The comparisons of Filter rows: (command value, English, French).
pub const OPS: [(&str, &str, &str); 12] = [
    ("equals", "equals", "est égal à"),
    ("not_equals", "does not equal", "n'est pas égal à"),
    ("greater", "is greater than", "est supérieur à"),
    ("greater_or_equal", "is at least", "est au moins"),
    ("less", "is less than", "est inférieur à"),
    ("less_or_equal", "is at most", "est au plus"),
    ("contains", "contains", "contient"),
    ("not_contains", "does not contain", "ne contient pas"),
    ("begins_with", "begins with", "commence par"),
    ("ends_with", "ends with", "se termine par"),
    ("is_null", "is empty (null)", "est vide (null)"),
    ("is_not_null", "is not empty", "n'est pas vide"),
];

/// The aggregations of Group by and Pivot: (command value, English, French).
pub const AGGS: [(&str, &str, &str); 8] = [
    ("count", "Count rows", "Compter les lignes"),
    (
        "count_distinct",
        "Count distinct rows",
        "Compter les lignes distinctes",
    ),
    ("sum", "Sum", "Somme"),
    ("average", "Average", "Moyenne"),
    ("median", "Median", "Médiane"),
    ("min", "Min", "Min"),
    ("max", "Max", "Max"),
    ("all_rows", "All rows", "Toutes les lignes"),
];

/// The joins of Merge queries: (command value, English, French).
pub const JOINS: [(&str, &str, &str); 6] = [
    (
        "left_outer",
        "Left outer (all of this, matches of the other)",
        "Externe gauche (toutes ces lignes, celles de l'autre qui correspondent)",
    ),
    ("right_outer", "Right outer", "Externe droite"),
    ("full_outer", "Full outer", "Externe entière"),
    (
        "inner",
        "Inner (matching rows only)",
        "Interne (lignes correspondantes seulement)",
    ),
    (
        "left_anti",
        "Left anti (rows of this only)",
        "Anti gauche (lignes de celle-ci seulement)",
    ),
    ("right_anti", "Right anti", "Anti droite"),
];

fn pick(l: Lang, (_, en, fr): (&'static str, &'static str, &'static str)) -> &'static str {
    l.t(en, fr)
}

/// Opens the window on the model's queries, with `new` queries (name, M) added (the Navigator's).
pub fn open(app: &mut App, new: Vec<(String, String)>, data_root: Option<String>) {
    // a former window's export answer is not shown again
    if exported(app).is_some() {
        app.output = None;
    }
    app.cmd.pq = Some(Editor {
        queries: Vec::new(),
        groups: Vec::new(),
        group_edit: None,
        group_ops: Vec::new(),
        selected: None,
        step: None,
        formula: String::new(),
        preview: None,
        error_context: None,
        error_counts: Vec::new(),
        date_kinds: Vec::new(),
        columns: Vec::new(),
        go_to: None,
        form: None,
        editing: None,
        rename: None,
        data_root,
        asked_files: false,
        busy: true,
        problem: None,
        said: None,
        look: app.prefs.pq_look,
        clash: false,
        generation: 1,
        pending: new,
        focus: None,
        advanced: None,
        filter: None,
        removed: Vec::new(),
        renaming: None,
        confirm: None,
        native: None,
        diagnosis: None,
        recording: pq_forms::Recording::default(),
        tab: EditorTab::Home,
        quality: false,
        distribution: false,
        profile: false,
        full: false,
        profiled: None,
        step_diff: false,
        diffed: None,
        deps: None,
        m_advanced: MAssist::default(),
        m_formula: MAssist::default(),
        formula_open: false,
        reordered: false,
        props: None,
        step_props: None,
        paste_read: None,
        clipboard: false,
        previews: crate::pq_cache::Previews::default(),
        reading: false,
        reading_call: None,
        queued: false,
        refresh_kept: false,
        carry: None,
        live: crate::pq_live::Live::default(),
    });
    app.run(
        Call {
            id: LIST,
            params: json!({}),
        },
        Then::Pq(Step::List(1)),
    );
}

/// Edit query: opens the window on the model's queries with `query` (a table's) selected.
pub fn open_on(app: &mut App, query: Option<String>) {
    open(app, Vec::new(), None);
    if let Some(e) = app.cmd.pq.as_mut() {
        e.focus = query;
    }
}

/// Transform data and the window's commands open the window when run without their values (a
/// ribbon or palette click); programmatic calls never do.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    // the session's diagnostics run from there too: the window shows what they record
    let recording = [
        pq_forms::DIAGNOSTICS,
        pq_forms::DIAGNOSTICS_START,
        pq_forms::DIAGNOSTICS_STOP,
    ];
    if let Some(id) = recording.into_iter().find(|x| *x == id) {
        if app.cmd.pq.is_none() {
            open(app, Vec::new(), None);
        }
        if let Some(e) = app.cmd.pq.as_mut() {
            e.tab = EditorTab::Tools;
        }
        read_diagnostics(app, id, id != pq_forms::DIAGNOSTICS_START);
        return true;
    }
    let open_it = match id {
        LIST => true,
        STEPS => params.get("name").is_none() && params.get("expression").is_none(),
        APPLY_STEP => params.get("step").is_none(),
        EDIT_STEP | REMOVE_STEP | MOVE_STEP => params.get("step").is_none(),
        APPLY => [
            "queries", "renamed", "removed", "groups", "moves", "loads", "includes",
        ]
        .iter()
        .all(|k| params.get(*k).is_none()),
        NEW => params.get("names").is_none() && params.get("of").is_none(),
        RENAME => params.get("queries").is_none(),
        FOLDING | NATIVE | DIAGNOSE | PROFILE | STEP_DIFF | DETECT_TYPES | crate::pq_combine::COMBINE => {
            params.get("name").is_none() && params.get("expression").is_none()
        }
        crate::pq_deps::DEPENDENCIES => params.get("queries").is_none(),
        // the queries list holds their buttons
        GROUP_ADD | GROUP_RENAME | GROUP_REMOVE | GROUP_ORDER => params.get("folder").is_none(),
        // Expand column's form reads them
        EXPAND_COLUMNS => params.get("column").is_none(),
        SET_GROUP | SET_LOAD | SET_REFRESH => params.get("name").is_none(),
        pq_forms::EXAMPLES => params.get("examples").is_none(),
        pq_forms::FUNCTIONS => params.get("queries").is_none(),
        _ => false,
    };
    if open_it {
        open(app, Vec::new(), None);
        if id == GROUP_ADD
            && let Some(e) = app.cmd.pq.as_mut()
        {
            e.group_edit = Some((GroupEdit::New, String::new()));
        }
        // Query dependencies: the editor's View tab with the diagram open
        if id == crate::pq_deps::DEPENDENCIES {
            if let Some(e) = app.cmd.pq.as_mut() {
                e.tab = EditorTab::View;
            }
            // read once the queries are listed
            let listed = app.cmd.pq.as_ref().is_some_and(|e| !e.queries.is_empty());
            if listed {
                open_dependencies(app);
            } else if let Some(e) = app.cmd.pq.as_mut() {
                e.deps = Some(crate::pq_deps::Deps::new());
            }
        }
        // Query diagnostics and View native query: the editor's Tools tab
        if matches!(id, NATIVE | DIAGNOSE)
            && let Some(e) = app.cmd.pq.as_mut()
        {
            e.tab = EditorTab::Tools;
        }
        // Detect data type: the editor's Transform tab
        if id == DETECT_TYPES
            && let Some(e) = app.cmd.pq.as_mut()
        {
            e.tab = EditorTab::Transform;
        }
        // Column profile: the editor with its View tab's profiling on
        if id == PROFILE
            && let Some(e) = app.cmd.pq.as_mut()
        {
            e.tab = EditorTab::View;
            e.quality = true;
            e.distribution = true;
            e.profile = true;
        }
        // Step changes: the editor with its View tab's comparison on
        if id == STEP_DIFF
            && let Some(e) = app.cmd.pq.as_mut()
        {
            e.tab = EditorTab::View;
            e.step_diff = true;
        }
    }
    open_it
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn step_rows(v: &Value) -> Vec<StepRow> {
    v.get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|x| StepRow {
            name: s(x, "name"),
            expression: s(x, "expression"),
            function: x.get("function").and_then(Value::as_str).map(str::to_string),
            settings: x.get("settings").filter(|v| v.is_object()).cloned(),
            input: x.get("input").and_then(Value::as_str).map(str::to_string),
            move_up: x.get("move_up").and_then(Value::as_bool).unwrap_or(false),
            move_down: x.get("move_down").and_then(Value::as_bool).unwrap_or(false),
            description: x.get("description").and_then(Value::as_str).map(str::to_string),
        })
        .collect()
}

/// The answer of one of the window's commands.
pub fn answer(app: &mut App, step: Step, r: Result<Value, String>) {
    let l = app.lang;
    let lang = crate::data_view::text_order(app);
    let Some(e) = app.cmd.pq.as_mut() else { return };
    match step {
        Step::List(g) if g == e.generation => {
            e.busy = false;
            match r {
                Ok(v) => {
                    let mut qs: Vec<Query> = v
                        .get("queries")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .take(MAX_QUERIES)
                        .map(|q| Query {
                            name: s(q, "name"),
                            source: s(q, "source"),
                            original: Some(s(q, "expression")),
                            draft: s(q, "expression"),
                            steps: None,
                            parameter: q.get("parameter").and_then(Value::as_bool).unwrap_or(false),
                            model_name: Some(s(q, "name")),
                            connectors: Vec::new(),
                            folding: None,
                            group: q.get("group").and_then(Value::as_str).map(str::to_string),
                            load: q.get("load").and_then(Value::as_bool).unwrap_or(true),
                            model_group: q.get("group").and_then(Value::as_str).map(str::to_string),
                            model_load: q.get("load").and_then(Value::as_bool).unwrap_or(true),
                            include: q
                                .get("include_in_refresh")
                                .and_then(Value::as_bool)
                                .unwrap_or(true),
                            model_include: q
                                .get("include_in_refresh")
                                .and_then(Value::as_bool)
                                .unwrap_or(true),
                            description: s(q, "description"),
                            model_description: s(q, "description"),
                            function_of: q.get("function_of").and_then(Value::as_str).map(str::to_string),
                            function: is_function(q),
                        })
                        .collect();
                    e.groups = group_names(&v);
                    for (name, m) in std::mem::take(&mut e.pending) {
                        qs.push(new_query(name, m));
                    }
                    let focus = e.focus.take();
                    let first = focus
                        .and_then(|f| qs.iter().position(|q| q.name == f))
                        .or_else(|| qs.iter().position(|q| q.source == "new"))
                        .or_else(|| qs.iter().position(|q| !q.parameter))
                        .or(if qs.is_empty() { None } else { Some(0) });
                    e.queries = qs;
                    // the diagram asked before the queries were listed
                    let deps = e.deps.is_some();
                    if let Some(i) = first {
                        select_query(app, i);
                    }
                    if deps {
                        open_dependencies(app);
                    }
                }
                Err(err) => e.problem = Some(clip(&err, 600)),
            }
        }
        Step::Steps(g, qi) if g == e.generation => {
            e.busy = false;
            match r {
                Ok(v) => took_steps(app, qi, &v, None, true),
                Err(err) => {
                    e.problem = Some(clip(&err, 600));
                    e.preview = Some(Err(clip(&err, 600)));
                    e.error_context = None;
                    e.error_counts.clear();
                }
            }
        }
        Step::Edit(g, qi) | Step::Extract(g, qi) if g == e.generation => {
            e.busy = false;
            // a renamed step: nothing to evaluate again (`rename_step`)
            let carried = e.carry.take() == Some(g);
            match r {
                Ok(v) => {
                    let before = carried.then(|| all_preview_keys(e));
                    let old: Vec<String> = e
                        .queries
                        .get(qi)
                        .and_then(|q| q.steps.as_ref())
                        .map(|rows| rows.iter().map(|r| r.name.clone()).collect())
                        .unwrap_or_default();
                    if let Some(q) = e.queries.get_mut(qi) {
                        q.draft = s(&v, "expression");
                        // Convert to parameter and back
                        if let Some(p) = v.get("parameter").and_then(Value::as_bool) {
                            q.parameter = p;
                        }
                        if carried {
                            let rows = step_rows(&v);
                            // the folding indicators follow the steps' new names, by place
                            if let Some(Ok(folds)) = q.folding.as_mut() {
                                for f in folds.iter_mut() {
                                    let at = old.iter().position(|n| *n == f.name);
                                    if let Some(r) = at.and_then(|i| rows.get(i)) {
                                        f.name.clone_from(&r.name);
                                    }
                                }
                            }
                            q.steps = Some(rows);
                        }
                    }
                    if let Some(b) = before {
                        carry_previews(e, &b);
                    }
                    // Extract previous: the new query, not loaded, after the others
                    if let Some(x) = v.get("extracted") {
                        let mut q = new_query(s(x, "name"), s(x, "expression"));
                        q.load = false;
                        e.queries.push(q);
                    }
                    e.form = None;
                    e.editing = None;
                    e.filter = None;
                    e.rename = None;
                    e.problem = None;
                    let step = v
                        .get("step")
                        .and_then(Value::as_str)
                        .or_else(|| v.get("result_step").and_then(Value::as_str))
                        .map(str::to_string);
                    took_steps(app, qi, &v, step, !carried);
                    follow_sample(app, qi);
                }
                Err(err) => e.problem = Some(clip(&err, 600)),
            }
        }
        Step::Preview(g, qi, name, key) => {
            e.reading = false;
            e.reading_call = None;
            // stopped for a newer step: nothing to show, the newer one is read next
            let stopped = matches!(&r, Err(err) if err == crate::dax_query::CANCELLED);
            if g == e.generation && !stopped {
                // kept when it holds the step's rows (an error is read again: a file may be fixed)
                if let (Some(k), Ok(v)) = (key, &r)
                    && v.get("error").is_none()
                {
                    e.previews.put(qi, k, v.clone());
                }
                if e.selected == Some(qi) && e.step.as_deref() == Some(name.as_str()) {
                    show_preview(e, r, l);
                    // a report opened again: its files are asked for once, as a refresh does
                    if e.data_root.is_none() && !e.asked_files && needs_files(e) {
                        e.asked_files = true;
                        crate::file_access::ask_for_query(app);
                        return;
                    }
                }
            }
            // the step shown changed meanwhile
            if std::mem::take(&mut e.queued) {
                read_preview(app);
            }
        }
        Step::Apply(g) if g == e.generation => {
            e.busy = false;
            match r {
                Ok(_) => {
                    let (tables, from) = loaded_queries(e);
                    app.cmd.pq = None;
                    crate::data_load::read(app, tables, &from, String::new());
                }
                Err(err) if err.contains(crate::actions::CHANGED_SINCE) => {
                    e.clash = true;
                    e.problem = Some(crate::tr!(
                        app.lang,
                        "Someone else changed a query while you were editing it: {err}. Close & Apply again replaces theirs with yours; closing without applying keeps it.",
                        "Quelqu'un d'autre a modifié une requête pendant que vous l'éditiez : {err}. Fermer et appliquer à nouveau remplace la sienne par la vôtre ; fermer sans appliquer la garde.",
                        err = clip(&err, 300)
                    ));
                }
                Err(err) => e.problem = Some(clip(&err, 800)),
            }
        }
        Step::Advanced(g, qi) if g == e.generation => {
            e.busy = false;
            match r {
                Ok(v) => {
                    if let Some(q) = e.queries.get_mut(qi) {
                        q.draft = s(&v, "expression");
                    }
                    e.advanced = None;
                    e.problem = None;
                    e.filter = None;
                    e.columns.clear();
                    took_steps(app, qi, &v, None, true);
                    follow_sample(app, qi);
                }
                // the text stays in the Advanced editor, the draft as it was
                Err(err) => e.problem = Some(clip(&err, 800)),
            }
        }
        Step::Values(g, qi, column, settings) if g == e.generation => {
            let Some(f) = e.filter.as_mut() else { return };
            if e.selected != Some(qi) || f.column != column {
                return;
            }
            match r {
                Ok(v) => {
                    let p = crate::get_data::preview_of(&v, VALUE_ROWS);
                    f.incomplete = p.truncated;
                    f.date_kind = date_kind_of(&v, &column);
                    let literal =
                        f.ty != "dateTime" || matches!(f.date_kind.as_deref(), Some("date" | "datetime"));
                    f.values = Some(Ok(if literal {
                        let read = distinct(lang, &p, &column);
                        match &settings {
                            Some(s) => ticked_as(read, s, f.date_kind.as_deref()),
                            None => read.into_iter().map(|x| (x, true)).collect(),
                        }
                    } else {
                        // a time or zoned value has no literal here: no value list
                        Vec::new()
                    }));
                }
                Err(err) => f.values = Some(Err(clip(&err, 600))),
            }
        }
        Step::ChooseNames(g, qi) if g == e.generation => {
            if e.selected != Some(qi) {
                return;
            }
            let Some(Form::Choose { names, kept }) = e.form.as_mut() else {
                return;
            };
            match r {
                Ok(v) => {
                    let mut list: Vec<(String, bool)> = v
                        .get("columns")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .map(|c| s(c, "name"))
                        .take(MAX_QUERIES)
                        .map(|n| {
                            let on = kept.contains(&n);
                            (n, on)
                        })
                        .collect();
                    // a column the step keeps that its input no longer has stays listed
                    for k in kept.iter() {
                        if !list.iter().any(|x| x.0 == *k) {
                            list.push((k.clone(), true));
                        }
                    }
                    *names = Some(Ok(list));
                }
                Err(err) => *names = Some(Err(clip(&err, 600))),
            }
        }
        Step::ExpandNames(g, qi, column) if g == e.generation => {
            if e.selected != Some(qi) {
                return;
            }
            let Some(Form::Expand {
                column: c,
                names,
                record,
                incomplete,
                ..
            }) = e.form.as_mut()
            else {
                return;
            };
            if *c != column {
                return;
            }
            match r {
                Ok(v) => {
                    // Load more keeps what was unticked; a new name comes ticked
                    let before: Vec<(String, bool)> = match names.take() {
                        Some(Ok(list)) => list,
                        _ => Vec::new(),
                    };
                    let list = v
                        .get("columns")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .take(MAX_QUERIES)
                        .map(|n| {
                            let on = before.iter().find(|b| b.0 == n).is_none_or(|b| b.1);
                            (n.to_string(), on)
                        })
                        .collect();
                    *names = Some(Ok(list));
                    *record = v.get("kind").and_then(Value::as_str) == Some("record");
                    *incomplete = v.get("complete").and_then(Value::as_bool) == Some(false);
                }
                Err(err) => *names = Some(Err(clip(&err, 600))),
            }
        }
        Step::Examples(g, qi, asked) if g == e.generation => {
            if e.selected == Some(qi)
                && let Some(Form::Examples(f)) = e.form.as_mut()
                && f.asked == asked
            {
                f.answer(r);
            }
        }
        Step::Combined(g, qi) if g == e.generation && e.selected == Some(qi) => {
            if let Some(Form::Combine(f)) = e.form.as_mut() {
                f.answer(r);
            }
        }
        Step::Follow(g, fi) if g == e.generation => {
            e.busy = false;
            match r {
                Ok(v) => {
                    if let Some(q) = e.queries.get_mut(fi) {
                        q.draft = s(&v, "expression");
                        q.steps = None;
                    }
                }
                Err(err) => e.problem = Some(clip(&err, 600)),
            }
        }
        Step::Functions(g) if g == e.generation => {
            if let Some(Form::Invoke(f)) = e.form.as_mut() {
                f.answer(r);
            }
        }
        // the session's own state, whatever the window did meanwhile
        Step::Recording(show) => match r {
            Ok(v) => e.recording = pq_forms::Recording::of(&v, show || e.recording.shown),
            Err(err) => e.problem = Some(clip(&err, 600)),
        },
        Step::New(g) | Step::NewUnloaded(g) if g == e.generation => {
            e.busy = false;
            match r {
                Ok(v) => {
                    let mut q = new_query(s(&v, "name"), s(&v, "expression"));
                    q.load = !matches!(step, Step::NewUnloaded(_));
                    // Create function: tied to its sample, in a group named after it with the
                    // sample and its parameters, as Desktop makes it
                    if v.get("m_attributes").is_some() {
                        q.function_of = v.get("of").and_then(Value::as_str).map(str::to_string);
                    }
                    e.queries.push(q);
                    if let Some(group) = v.get("group").and_then(Value::as_str) {
                        let group = e
                            .groups
                            .iter()
                            .find(|x| x.eq_ignore_ascii_case(group))
                            .cloned()
                            .unwrap_or_else(|| group.to_string());
                        ensure_group(e, &group);
                        for n in v.get("grouped").and_then(Value::as_array).into_iter().flatten() {
                            let n = n.as_str().unwrap_or_default();
                            if let Some(x) = e.queries.iter_mut().find(|x| x.name == n) {
                                x.group = Some(group.clone());
                            }
                        }
                    }
                    let i = e.queries.len().saturating_sub(1);
                    select_query(app, i);
                }
                Err(err) => e.problem = Some(clip(&err, 600)),
            }
        }
        Step::Detected(g) if g == e.generation => {
            e.busy = false;
            match r {
                Ok(v) => match v.get("change_type").filter(|x| !x.is_null()) {
                    Some(step) => transform(app, step.clone()),
                    None => {
                        let why = app.lang.t(
                            "These columns hold tables, records or lists: expand them first.",
                            "Ces colonnes contiennent des tables, des enregistrements ou des listes : développez-les d'abord.",
                        );
                        e.problem = Some(why.into());
                    }
                },
                Err(err) => e.problem = Some(clip(&err, 600)),
            }
        }
        Step::Rename(g, qi, new_name) if g == e.generation => {
            e.busy = false;
            match r {
                Ok(v) => {
                    // a rename changes no evaluation: the previews read follow the new names
                    let before = all_preview_keys(e);
                    if let Some(q) = e.queries.get_mut(qi) {
                        let old = std::mem::replace(&mut q.name, new_name.clone());
                        for f in &mut e.queries {
                            if f.function_of.as_ref() == Some(&old) {
                                f.function_of = Some(new_name.clone());
                            }
                        }
                    }
                    let mut reread = false;
                    for x in v.get("queries").and_then(Value::as_array).into_iter().flatten() {
                        let name = s(x, "name");
                        if let Some((i, q)) = e.queries.iter_mut().enumerate().find(|(_, q)| q.name == name) {
                            q.draft = s(x, "expression");
                            q.steps = None;
                            reread |= e.selected == Some(i);
                        }
                    }
                    carry_previews(e, &before);
                    e.renaming = None;
                    e.problem = None;
                    if reread && let Some(i) = e.selected {
                        select_query(app, i);
                    }
                }
                Err(err) => e.problem = Some(clip(&err, 600)),
            }
        }
        Step::Folding(g, qi) if g == e.generation => {
            if let Some(q) = e.queries.get_mut(qi) {
                q.folding = Some(r.map(|v| folds(&v)).map_err(|err| clip(&err, 600)));
            }
        }
        Step::Diagnose(g, qi, step) if g == e.generation => {
            if e.selected != Some(qi) {
                return;
            }
            let Some(d) = e.diagnosis.as_mut().filter(|d| d.step == step) else {
                return;
            };
            d.result = Some(r.map(|v| diagnosis_of(&v, l)).map_err(|err| clip(&err, 600)));
        }
        Step::Native(g, qi, step) if g == e.generation => {
            if e.selected != Some(qi) {
                return;
            }
            let Some(n) = e.native.as_mut().filter(|n| n.step == step) else {
                return;
            };
            n.text = Some(match r {
                Ok(v) => match v.get("native").and_then(Value::as_str) {
                    Some(text) => Ok((text.to_string(), s(&v, "kind"))),
                    None => Err(s(&v, "reason")),
                },
                Err(err) => Err(clip(&err, 600)),
            });
        }
        Step::Deps(g) if g == e.generation => {
            if let Some(d) = e.deps.as_mut() {
                d.graph = Some(
                    r.map(|v| crate::pq_deps::Graph::of(&v))
                        .map_err(|err| clip(&err, 600)),
                );
            }
        }
        Step::Profile(g, qi, name)
            if g == e.generation
                && e.selected == Some(qi)
                && e.step.as_deref() == Some(name.as_str())
                && e.profiling() =>
        {
            e.profiled = Some(r.map(|v| Profile::of(&v)).map_err(|err| clip(&err, 600)));
        }
        Step::StepDiff(g, qi, name)
            if g == e.generation
                && e.selected == Some(qi)
                && e.step.as_deref() == Some(name.as_str())
                && e.step_diff =>
        {
            e.diffed = Some(r.map_err(|err| clip(&err, 600)));
        }
        Step::LiveText(n) => crate::pq_live::text_answer(app, n, r),
        Step::LiveRows(n) => crate::pq_live::rows_answer(app, n, r),
        Step::Format(g, advanced) if g == e.generation => {
            e.busy = false;
            match r {
                Ok(v) => {
                    let text = s(&v, "expression");
                    if advanced {
                        if let Some(a) = e.advanced.as_mut() {
                            *a = text;
                        }
                    } else {
                        e.formula = text;
                    }
                    e.problem = None;
                }
                // the text stays as it was
                Err(err) => e.problem = Some(clip(&err, 800)),
            }
        }
        _ => {}
    }
}

/// The group folders of a `query.list` answer.
fn group_names(v: &Value) -> Vec<String> {
    v.get("groups")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|g| g.get("folder").and_then(Value::as_str))
        .take(MAX_QUERIES)
        .map(str::to_string)
        .collect()
}

/// Whether the window lists group `folder` (names compare without case, as the engine's).
fn has_group(e: &Editor, folder: &str) -> bool {
    e.groups.iter().any(|g| g.eq_ignore_ascii_case(folder))
}

/// `name` with its leading group path `from` replaced by `to` (none: the path dropped), when it
/// is `from` or one of its subgroups.
fn moved_path(name: &str, from: &str, to: Option<&str>) -> Option<Option<String>> {
    let rest = if name.eq_ignore_ascii_case(from) {
        ""
    } else {
        let head = name.get(..from.len())?;
        let tail = name.get(from.len()..)?;
        if !head.eq_ignore_ascii_case(from) || !tail.starts_with('\\') {
            return None;
        }
        tail
    };
    Some(match (to, rest.strip_prefix('\\')) {
        (Some(t), _) => Some(format!("{t}{rest}")),
        (None, Some(r)) => Some(r.to_string()),
        (None, None) => None,
    })
}

/// Group `from` and its subgroups renamed to `to` (none: moved up to the top level), in the
/// window's list and in its queries' groups.
fn move_groups(e: &mut Editor, from: &str, to: Option<&str>) {
    let mut groups: Vec<String> = Vec::with_capacity(e.groups.len());
    for g in std::mem::take(&mut e.groups) {
        let g = match moved_path(&g, from, to) {
            Some(Some(n)) => n,
            Some(None) => continue,
            None => g,
        };
        if !groups.iter().any(|x| x.eq_ignore_ascii_case(&g)) {
            groups.push(g);
        }
    }
    e.groups = tree_order(&groups);
    for q in &mut e.queries {
        if let Some(g) = q.group.as_deref()
            && let Some(n) = moved_path(g, from, to)
        {
            q.group = n;
        }
    }
}

/// Lists group `folder` and its parents in the window (as the engine creates them).
fn ensure_group(e: &mut Editor, folder: &str) {
    let mut path = String::new();
    for part in folder.split('\\') {
        if !path.is_empty() {
            path.push('\\');
        }
        path.push_str(part);
        if !has_group(e, &path) {
            e.groups.push(path.clone());
        }
    }
    e.groups = tree_order(&e.groups);
}

/// Moves query `qi` to `group` (`None`: out of every group) in the window; Close & Apply
/// writes it (`query.apply` `moves`).
pub fn move_to_group(app: &mut App, qi: usize, group: Option<String>) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    // a group named in another case is that group
    let group = group.map(|g| {
        e.groups
            .iter()
            .find(|x| x.eq_ignore_ascii_case(&g))
            .cloned()
            .unwrap_or(g)
    });
    if let Some(g) = &group {
        ensure_group(e, g);
    }
    if let Some(q) = e.queries.get_mut(qi) {
        q.group = group;
    }
    e.group_edit = None;
}

/// Values Expand's Load more reads.
const EXPAND_MORE: u64 = 100_000;

/// Expand column's list: the nested columns of `column` at the step shown, read from the data
/// (`query.expand_columns`; `more`: Load more).
fn read_expand(app: &mut App, column: &str, more: bool) {
    let Some(e) = app.cmd.pq.as_ref() else { return };
    let Some(qi) = e.selected else { return };
    let Some(q) = e.queries.get(qi) else { return };
    let mut p = json!({"expression": q.draft, "column": column});
    if let Some(st) = &e.step {
        p["step"] = json!(st);
    }
    if more {
        p["limit"] = json!(EXPAND_MORE);
    }
    let p = with_drafts(e, qi, eval_params(e, q, p));
    let g = e.generation;
    app.run(
        Call {
            id: EXPAND_COLUMNS,
            params: p,
        },
        Then::Pq(Step::ExpandNames(g, qi, column.to_string())),
    );
}

/// Column from examples: looks for the formula of what is typed.
fn find_formula(app: &mut App) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(qi) = e.selected else { return };
    let Some(Form::Examples(f)) = e.form.as_mut() else {
        return;
    };
    f.asked.clone_from(&f.typed);
    f.step.clone_from(&e.step);
    f.searching = true;
    let asked = f.asked.clone();
    let mut p = json!({"examples": f.examples(), "limit": PREVIEW_ROWS});
    if !f.columns.is_empty() {
        p["columns"] = json!(f.columns);
    }
    let Some(q) = e.queries.get(qi) else { return };
    p["expression"] = json!(q.draft);
    if let Some(st) = &e.step {
        p["step"] = json!(st);
    }
    let p = with_drafts(e, qi, eval_params(e, q, p));
    let g = e.generation;
    app.run(
        Call {
            id: pq_forms::EXAMPLES,
            params: p,
        },
        Then::Pq(Step::Examples(g, qi, asked)),
    );
}

/// Reads the function queries Invoke custom function offers, the window's drafts first.
fn read_functions(app: &mut App) {
    let Some(e) = app.cmd.pq.as_ref() else { return };
    let drafts: Vec<Value> = e
        .queries
        .iter()
        .map(|q| json!({"name": q.name, "expression": q.draft}))
        .collect();
    let g = e.generation;
    app.run(
        Call {
            id: pq_forms::FUNCTIONS,
            params: json!({"queries": drafts}),
        },
        Then::Pq(Step::Functions(g)),
    );
}

/// Tools › Start diagnostics, Stop diagnostics, or the recording as it is (`id`).
fn diagnostics(app: &mut App, id: &'static str) {
    if let Some(e) = app.cmd.pq.as_mut() {
        e.problem = None;
        if id == pq_forms::DIAGNOSTICS_STOP {
            e.diagnosis = None;
            e.native = None;
        }
    }
    read_diagnostics(app, id, id == pq_forms::DIAGNOSTICS_STOP);
}

/// Runs `id`, one of the diagnostics' commands; `show`: what was recorded is shown.
fn read_diagnostics(app: &mut App, id: &'static str, show: bool) {
    app.run(
        Call {
            id,
            params: json!({}),
        },
        Then::Pq(Step::Recording(show)),
    );
}

/// The groups of the same parent as `folder` (none: the top level), in the window's order.
fn siblings(e: &Editor, folder: &str) -> Vec<String> {
    let parent = |f: &str| f.rsplit_once('\\').map(|(p, _)| p.to_ascii_lowercase());
    let mine = parent(folder);
    e.groups.iter().filter(|g| parent(g) == mine).cloned().collect()
}

/// The window's groups as a tree: each group followed by its subgroups, siblings in the list's
/// order (a group whose parent is not listed at the top level).
fn tree_order(groups: &[String]) -> Vec<String> {
    let lower: Vec<String> = groups.iter().map(|g| g.to_ascii_lowercase()).collect();
    let parents: Vec<Option<usize>> = lower
        .iter()
        .map(|k| {
            let (p, _) = k.rsplit_once('\\')?;
            lower.iter().position(|x| x == p)
        })
        .collect();
    let children = |of: Option<usize>| -> Vec<usize> {
        (0..groups.len())
            .rev()
            .filter(|&j| parents.get(j).copied().flatten() == of)
            .collect()
    };
    let mut out = Vec::with_capacity(groups.len());
    let mut stack = children(None);
    while let Some(i) = stack.pop() {
        if out.len() >= groups.len() {
            break;
        }
        if let Some(g) = groups.get(i) {
            out.push(g.clone());
        }
        stack.extend(children(Some(i)));
    }
    out
}

/// Moves group `folder` to place `at` among its sibling groups in the window; Close & Apply
/// writes it (`query.apply` `groups` `order`).
pub fn order_group(app: &mut App, folder: &str, at: usize) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(actual) = e.groups.iter().find(|g| g.eq_ignore_ascii_case(folder)).cloned() else {
        return;
    };
    let mut sibs = siblings(e, &actual);
    let Some(from) = sibs.iter().position(|g| *g == actual) else {
        return;
    };
    let at = at.min(sibs.len().saturating_sub(1));
    if from == at {
        return;
    }
    let g = sibs.remove(from);
    sibs.insert(at, g);
    // the siblings take their new order in the places they held in the list
    let mut next = sibs.into_iter();
    let parent = |f: &str| f.rsplit_once('\\').map(|(p, _)| p.to_ascii_lowercase());
    let mine = parent(&actual);
    let reordered: Vec<String> = e
        .groups
        .iter()
        .map(|g| {
            if parent(g) == mine {
                next.next().unwrap_or_else(|| g.clone())
            } else {
                g.clone()
            }
        })
        .collect();
    e.groups = tree_order(&reordered);
    e.group_ops
        .push(json!({"op": "order", "folder": actual, "position": at}));
}

/// Enable load of query `qi` on or off in the window; Close & Apply writes it (`query.apply`
/// `loads`).
pub fn set_load(app: &mut App, qi: usize, load: bool) {
    if let Some(q) = app.cmd.pq.as_mut().and_then(|e| e.queries.get_mut(qi)) {
        q.load = load;
    }
}

/// Include in report refresh of query `qi` on or off in the window; Close & Apply writes it
/// (`query.apply` `includes`, as `query.set_refresh`).
pub fn set_include(app: &mut App, qi: usize, include: bool) {
    if let Some(q) = app.cmd.pq.as_mut().and_then(|e| e.queries.get_mut(qi)) {
        q.include = include;
    }
}

/// The query Move up (`up`) or Move down passes: the one before or after query `qi` among the
/// queries of its group, as the list shows them (none at the group's ends).
pub fn query_neighbour(e: &Editor, qi: usize, up: bool) -> Option<usize> {
    let q = e.queries.get(qi)?;
    let same = |x: &Query| match (&x.group, &q.group) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        (a, b) => a.is_none() && b.is_none(),
    };
    if up {
        (0..qi).rev().find(|&j| e.queries.get(j).is_some_and(same))
    } else {
        (qi.saturating_add(1)..e.queries.len()).find(|&j| e.queries.get(j).is_some_and(same))
    }
}

/// Move up or Move down of query `qi` among its group's queries in the window; Close & Apply
/// writes the list's order (`query.apply` `order`, as `query.move`).
pub fn move_query(app: &mut App, qi: usize, up: bool) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(j) = query_neighbour(e, qi, up) else {
        return;
    };
    e.queries.swap(qi, j);
    e.previews.swap(qi, j);
    e.reordered = true;
    // the window's questions and fields name queries by their place
    e.confirm = None;
    if matches!(e.group_edit, Some((GroupEdit::MoveNew(_), _))) {
        e.group_edit = None;
    }
    if let Some(p) = e.props.as_mut() {
        p.query = if p.query == qi {
            j
        } else if p.query == j {
            qi
        } else {
            p.query
        };
    }
    let selected = match e.selected {
        Some(x) if x == qi => Some(j),
        Some(x) if x == j => Some(qi),
        other => other,
    };
    // older answers name the old places
    e.generation = e.generation.wrapping_add(1);
    e.busy = false;
    e.selected = None;
    if let Some(i) = selected {
        select_query(app, i);
    }
}

/// Opens query `qi`'s Properties with what the window has.
pub fn open_props(app: &mut App, qi: usize) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(q) = e.queries.get(qi) else { return };
    e.props = Some(QueryProps {
        query: qi,
        name: q.name.clone(),
        description: q.description.clone(),
        load: q.load,
        include: q.include,
        focus: true,
    });
    e.renaming = None;
}

/// Properties › OK: Enable load, Include in report refresh and the description held in the
/// window until Close & Apply; a new name renamed in the window's drafts (`query.rename`).
pub fn props_ok(app: &mut App) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(p) = e.props.take() else { return };
    let Some(q) = e.queries.get_mut(p.query) else {
        return;
    };
    if !q.parameter {
        q.load = p.load;
        q.include = p.include && p.load;
    }
    q.description = p.description.trim().to_string();
    let name = p.name.trim().to_string();
    if name.is_empty() || name == q.name {
        return;
    }
    if e.selected == Some(p.query) {
        rename_query(app, &name);
    } else {
        // the rename runs on the selected query
        select_query(app, p.query);
        rename_query(app, &name);
    }
}

/// Opens step `step`'s Properties with its name and description.
pub fn open_step_props(app: &mut App, step: &str) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let description = e
        .selected
        .and_then(|i| e.queries.get(i))
        .and_then(|q| q.steps.as_ref())
        .and_then(|rows| rows.iter().find(|r| r.name == step))
        .and_then(|r| r.description.clone())
        .unwrap_or_default();
    e.step_props = Some(StepProps {
        step: step.to_string(),
        name: step.to_string(),
        description,
        focus: true,
    });
    e.rename = None;
}

/// A step's Properties › OK: its new name and description (`query.edit_step`).
pub fn step_props_ok(app: &mut App) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(p) = e.step_props.take() else { return };
    let current = e
        .selected
        .and_then(|i| e.queries.get(i))
        .and_then(|q| q.steps.as_ref())
        .and_then(|rows| rows.iter().find(|r| r.name == p.step))
        .and_then(|r| r.description.clone())
        .unwrap_or_default();
    let name = p.name.trim();
    let description = p.description.trim();
    let mut params = json!({"step": p.step});
    if !name.is_empty() && name != p.step {
        params["new_name"] = json!(name);
    }
    if description != current.trim() {
        params["description"] = if description.is_empty() {
            Value::Null
        } else {
            json!(description)
        };
    }
    if params.get("new_name").is_none() && params.get("description").is_none() {
        return;
    }
    // a name and a comment change no evaluation (`rename_step`)
    if edit_sent(app, EDIT_STEP, params)
        && let Some(e) = app.cmd.pq.as_mut()
    {
        e.carry = Some(e.generation);
    }
}

/// The longest first line of a text pasted that is taken for its query's name.
const MAX_NAME_LINE: usize = 200;

/// A query as its Copy writes it: its name in a comment, then its M.
pub(crate) fn copied_query(name: &str, m: &str) -> String {
    match name.contains(['\n', '\r']) || name.len() > MAX_NAME_LINE {
        true => m.to_string(),
        false => format!("// {name}\n{m}"),
    }
}

/// The name a copied query starts with ([`copied_query`]), when it has one, and its M.
fn pasted_query(text: &str) -> (Option<&str>, &str) {
    let named = || {
        let (line, m) = text.strip_prefix("// ")?.split_once('\n')?;
        let (name, m) = (line.trim(), m.trim_start());
        let ok = !name.is_empty() && name.len() <= MAX_NAME_LINE && !m.is_empty();
        // (a comment of several lines, or before another, is the query's own)
        (ok && !m.starts_with("//") && !m.starts_with("/*")).then_some((name, m))
    };
    named().map_or((None, text), |(name, m)| (Some(name), m))
}

/// Paste in the queries list: a new query whose M is the text pasted, under the name a query's Copy
/// writes before it, else Query1, Query2… (`query.new` `blank` with its `expression`, which must be M).
pub fn paste_query(app: &mut App, text: &str) {
    let l = app.lang;
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let text = text.trim();
    if text.is_empty() {
        e.problem = Some(
            l.t(
                "The clipboard holds no text to paste.",
                "Le presse-papiers ne contient aucun texte à coller.",
            )
            .into(),
        );
        return;
    }
    let (name, m) = pasted_query(text);
    let mut p = json!({"kind": "blank", "expression": m, "names": names(e)});
    if let Some(name) = name {
        p["new_name"] = json!(name);
    }
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(Call { id: NEW, params: p }, Then::Pq(Step::New(g)));
}

/// The queries menu's Paste: the shell reads the system clipboard (now on the desktop, later in
/// the browser; [`poll_paste`] takes it).
pub fn paste_from_menu(app: &mut App) {
    let slot: crate::canvas::ClipSlot = std::rc::Rc::new(std::cell::RefCell::new(None));
    match &app.shell.read_clipboard {
        Some(read) => read(slot.clone()),
        None => return,
    }
    if let Some(e) = app.cmd.pq.as_mut() {
        e.paste_read = Some(slot);
    }
    poll_paste(app);
}

/// Takes a finished clipboard read of the queries menu's Paste.
pub fn poll_paste(app: &mut App) {
    let l = app.lang;
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(slot) = &e.paste_read else { return };
    let got = slot.borrow_mut().take();
    let Some(r) = got else { return };
    e.paste_read = None;
    match r {
        Ok(text) if text.len() <= crate::canvas::MAX_CLIP_TEXT => paste_query(app, &text),
        Ok(_) => {
            e.problem = Some(
                l.t(
                    "The clipboard's text is too long to paste here.",
                    "Le texte du presse-papiers est trop long pour être collé ici.",
                )
                .into(),
            );
        }
        Err(why) => e.problem = Some(clip(&why, 300)),
    }
}

/// Deletes group `folder` in the window: its queries and subgroups move up a level, none is
/// deleted; Close & Apply writes it (`query.apply` `groups`).
pub fn remove_group(app: &mut App, folder: &str) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let parent = folder.rsplit_once('\\').map(|(p, _)| p.to_string());
    move_groups(e, folder, parent.as_deref());
    if let Some(pa) = &parent {
        ensure_group(e, pa);
    }
    e.group_ops.push(json!({"op": "remove", "folder": folder}));
}

/// The group name field's OK: a new group, a renamed group or a move to a new group, in the
/// window until Close & Apply.
pub fn group_done(app: &mut App) {
    let l = app.lang;
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some((what, text)) = e.group_edit.clone() else {
        return;
    };
    let text = text.trim().to_string();
    if text.is_empty() {
        return;
    }
    let taken = crate::tr!(
        l,
        "A query group already has the name `{text}`",
        "Un groupe de requêtes porte déjà le nom `{text}`",
        text
    );
    match what {
        GroupEdit::New => {
            if has_group(e, &text) {
                e.problem = Some(taken);
                return;
            }
            ensure_group(e, &text);
            e.group_ops.push(json!({"op": "add", "folder": text}));
        }
        GroupEdit::Rename(folder) => {
            if !folder.eq_ignore_ascii_case(&text) && has_group(e, &text) {
                e.problem = Some(taken);
                return;
            }
            if moved_path(&text, &folder, None).is_some() && !folder.eq_ignore_ascii_case(&text) {
                e.problem = Some(crate::tr!(
                    l,
                    "A group cannot move under itself: `{folder}`",
                    "Un groupe ne peut pas aller sous lui-même : `{folder}`",
                    folder
                ));
                return;
            }
            move_groups(e, &folder, Some(&text));
            ensure_group(e, &text);
            e.group_ops
                .push(json!({"op": "rename", "folder": folder, "new_folder": text}));
        }
        GroupEdit::MoveNew(qi) => {
            move_to_group(app, qi, Some(text));
            return;
        }
    }
    e.problem = None;
    e.group_edit = None;
}

/// Format (Advanced editor, formula bar): the text laid out by `m.format`, nothing applied.
pub fn format_text(app: &mut App, advanced: bool) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let text = if advanced {
        e.advanced.clone()
    } else {
        e.step.as_ref().map(|_| e.formula.clone())
    };
    let Some(text) = text.filter(|t| !t.trim().is_empty()) else {
        return;
    };
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(
        Call {
            id: FORMAT,
            params: json!({"expression": text}),
        },
        Then::Pq(Step::Format(g, advanced)),
    );
}

/// View › Query dependencies: opens the diagram and reads the graph of the window's queries
/// (`query.dependencies`, the drafts as they are).
pub fn open_dependencies(app: &mut App) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let queries: Vec<Value> = e
        .queries
        .iter()
        .map(|q| json!({"name": q.name, "expression": q.draft, "load": q.source != "query"}))
        .collect();
    e.deps = Some(crate::pq_deps::Deps::new());
    e.form = None;
    e.filter = None;
    let g = e.generation;
    app.run(
        Call {
            id: crate::pq_deps::DEPENDENCIES,
            params: json!({"queries": queries}),
        },
        Then::Pq(Step::Deps(g)),
    );
}

/// Reads the profile of the step shown (`query.profile`) while a profiling view is on: over the
/// top 1000 rows or the entire data set, with the first picked column's profile when Column
/// profile is on.
pub fn refresh_profile(app: &mut App) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    e.profiled = None;
    if !e.profiling() {
        return;
    }
    let (Some(qi), Some(step)) = (e.selected, e.step.clone()) else {
        return;
    };
    let Some(q) = e.queries.get(qi) else { return };
    let mut p = json!({"expression": q.draft, "step": step, "full": e.full});
    // a column the step shown has (the preview's, once read)
    let has = |c: &String| match &e.preview {
        Some(Ok(p)) => p.columns.iter().any(|(n, _)| n == c),
        _ => true,
    };
    if e.profile
        && let Some(c) = e.columns.first().filter(|c| has(c))
    {
        p["column"] = json!(c);
    }
    if let Some(r) = &e.data_root {
        p["data_root"] = json!(r);
    }
    let p = with_drafts(e, qi, p);
    let g = e.generation;
    app.run(
        Call {
            id: PROFILE,
            params: p,
        },
        Then::Pq(Step::Profile(g, qi, step)),
    );
}

/// Reads the step shown against the one before it (`query.step_diff`) while View › Step changes
/// is on.
pub fn refresh_step_diff(app: &mut App) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    e.diffed = None;
    if !e.step_diff {
        return;
    }
    let (Some(qi), Some(step)) = (e.selected, e.step.clone()) else {
        return;
    };
    let Some(q) = e.queries.get(qi) else { return };
    let p = eval_params(e, q, json!({"expression": q.draft, "step": step}));
    let p = with_drafts(e, qi, p);
    let g = e.generation;
    app.run(
        Call {
            id: STEP_DIFF,
            params: p,
        },
        Then::Pq(Step::StepDiff(g, qi, step)),
    );
}

/// A query new in the window (not in the model yet).
fn new_query(name: String, m: String) -> Query {
    Query {
        name,
        source: "new".into(),
        original: None,
        draft: m,
        steps: None,
        parameter: false,
        model_name: None,
        connectors: Vec::new(),
        folding: None,
        group: None,
        load: true,
        model_group: None,
        model_load: true,
        include: true,
        model_include: true,
        description: String::new(),
        model_description: String::new(),
        function_of: None,
        function: false,
    }
}

/// The parameters every evaluation of the selected query's draft takes: the folder file
/// functions may read and the connectors the query calls.
fn eval_params(e: &Editor, q: &Query, mut p: Value) -> Value {
    if let Some(r) = &e.data_root {
        p["data_root"] = json!(r);
    }
    if !q.connectors.is_empty() {
        p["allow_connectors"] = json!(q.connectors);
    }
    p
}

/// `p` with the drafts of the window's other queries that Close & Apply would write
/// (`queries`): a preview of query `qi` reads them as the window has them (a merge with a changed
/// query, a reference to a renamed or new one).
fn with_drafts(e: &Editor, qi: usize, mut p: Value) -> Value {
    let drafts: Vec<Value> = e
        .queries
        .iter()
        .enumerate()
        .filter(|(i, q)| *i != qi && (q.changed() || q.renamed()))
        .map(|(_, q)| json!({"name": q.name, "expression": q.draft}))
        .collect();
    if !drafts.is_empty() {
        p["queries"] = json!(drafts);
    }
    p
}

/// `p` evaluated as query `qi` is in the window: its folder, its connectors, the other drafts.
pub(crate) fn evaluated(e: &Editor, qi: usize, p: Value) -> Value {
    match e.queries.get(qi) {
        Some(q) => with_drafts(e, qi, eval_params(e, q, p)),
        None => p,
    }
}

/// Query `qi` changed: a function tied to it is written anew from it, so the queries that call it
/// show what they will load; a function changed itself follows its sample no more (as Close & Apply
/// does in the model).
fn follow_sample(app: &mut App, qi: usize) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(q) = e.queries.get_mut(qi) else { return };
    q.function_of = None;
    let (name, m) = (q.name.clone(), q.draft.clone());
    let Some(fi) = e
        .queries
        .iter()
        .position(|f| f.function_of.as_ref() == Some(&name))
    else {
        return;
    };
    let drafts: Vec<Value> = e
        .queries
        .iter()
        .map(|q| json!({"name": q.name, "expression": q.draft}))
        .collect();
    let p = json!({"expression": m, "of": name, "names": names(e), "queries": drafts});
    e.busy = true;
    let g = e.generation;
    app.run(
        Call {
            id: CREATE_FUNCTION,
            params: p,
        },
        Then::Pq(Step::Follow(g, fi)),
    );
}

/// Combine files' OK: the queries it wrote come beside the one shown, which reads them.
fn take_combined(app: &mut App, v: &Value) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(qi) = e.selected else { return };
    for x in v.get("queries").and_then(Value::as_array).into_iter().flatten() {
        let mut q = new_query(s(x, "name"), s(x, "expression"));
        q.load = false;
        q.function_of = x.get("function_of").and_then(Value::as_str).map(str::to_string);
        q.function = q.function_of.is_some();
        if let Some(group) = x.get("group").and_then(Value::as_str) {
            ensure_group(e, group);
            q.group = Some(group.to_string());
        }
        e.queries.push(q);
    }
    if let Some(q) = e.queries.get_mut(qi) {
        q.draft = s(v, "expression");
    }
    e.form = None;
    e.problem = None;
    e.columns.clear();
    let step = v.get("step").and_then(Value::as_str).map(str::to_string);
    took_steps(app, qi, v, step, true);
}

/// Reads query `qi`'s folding indicators.
fn read_folding(app: &mut App, qi: usize) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(q) = e.queries.get_mut(qi) else { return };
    q.folding = None;
    let Some(q) = e.queries.get(qi) else { return };
    let p = eval_params(e, q, json!({"expression": q.draft}));
    let g = e.generation;
    app.run(
        Call {
            id: FOLDING,
            params: p,
        },
        Then::Pq(Step::Folding(g, qi)),
    );
}

/// Whether the source runs a part of the query at one of its steps. Where it runs none (a file), the indicators have
/// nothing to tell and are not shown.
fn some_fold(f: &[Fold]) -> bool {
    f.iter().any(|x| x.folding != "not_folded")
}

/// The folding indicators of a `query.folding` answer.
fn folds(v: &Value) -> Vec<Fold> {
    v.get("steps")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|x| Fold {
            name: s(x, "name"),
            folding: s(x, "folding"),
            native: x
                .get("native_available")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            reason: s(x, "reason"),
        })
        .collect()
}

/// The first step's diagnosis of a `query.diagnose` answer.
fn diagnosis_of(v: &Value, l: Lang) -> Diagnosis {
    let st = v.pointer("/steps/0").cloned().unwrap_or(Value::Null);
    let n = |x: &Value, k: &str| x.get(k).and_then(Value::as_u64);
    Diagnosis {
        elapsed_ms: n(&st, "elapsed_ms").unwrap_or(0),
        rows: n(&st, "rows"),
        error: st
            .get("error")
            .and_then(Value::as_str)
            .map(|e| crate::engine_words::said(l, e).into_owned()),
        requests: st
            .get("requests")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|r| {
                (
                    s(r, "kind"),
                    s(r, "connector"),
                    n(r, "rows").unwrap_or(0),
                    n(r, "elapsed_ms").unwrap_or(0),
                    s(r, "text"),
                )
            })
            .collect(),
    }
}

/// Diagnose step `step` of the selected query.
pub fn diagnose(app: &mut App, step: &str) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(qi) = e.selected else { return };
    e.native = None;
    e.diagnosis = Some(DiagView {
        step: step.to_string(),
        result: None,
    });
    let Some(q) = e.queries.get(qi) else { return };
    let p = eval_params(e, q, json!({"expression": q.draft, "step": step}));
    let g = e.generation;
    app.run(
        Call {
            id: DIAGNOSE,
            params: p,
        },
        Then::Pq(Step::Diagnose(g, qi, step.to_string())),
    );
}

/// View native query of step `step` of the selected query.
pub fn view_native(app: &mut App, step: &str) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(qi) = e.selected else { return };
    e.diagnosis = None;
    e.native = Some(NativeView {
        step: step.to_string(),
        text: None,
    });
    let Some(q) = e.queries.get(qi) else { return };
    let p = eval_params(e, q, json!({"expression": q.draft, "step": step}));
    let g = e.generation;
    app.run(
        Call {
            id: NATIVE,
            params: p,
        },
        Then::Pq(Step::Native(g, qi, step.to_string())),
    );
}

/// The distinct values of column `name` in a preview, in their order (null first, texts in the
/// model's language), at most [`VALUE_ROWS`].
fn distinct(lang: TextOrder, p: &Preview, name: &str) -> Vec<Value> {
    let Some(at) = p.columns.iter().position(|(n, _)| n == name) else {
        return Vec::new();
    };
    let mut out: Vec<Value> = Vec::new();
    for row in &p.rows {
        let v = row.get(at).cloned().unwrap_or(Value::Null);
        if !out.contains(&v) {
            out.push(v);
        }
        if out.len() >= VALUE_ROWS {
            break;
        }
    }
    out.sort_by(|a, b| crate::data_view::cmp_cells(lang, a, b));
    out
}

/// Whether a filter menu lists the values of a column of type `ty` (text, numbers, true/false:
/// the values M writes as literals).
pub fn lists_values(ty: &str) -> bool {
    matches!(ty, "string" | "int64" | "double" | "decimal" | "boolean")
}

/// A filter menu's values ticked as a value-list filter's settings keep them: those it lists
/// (every other with `exclude`); a value it lists that was not read is added, so OK keeps it.
fn ticked_as(read: Vec<Value>, settings: &Value, date_kind: Option<&str>) -> Vec<(Value, bool)> {
    let listed: Vec<Value> = settings
        .get("values")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let exclude = settings.get("exclude").and_then(Value::as_bool).unwrap_or(false);
    // a number reads back as 2.0 where the preview gives 2
    let same = |a: &Value, b: &Value| match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    };
    let mut out: Vec<(Value, bool)> = read
        .into_iter()
        .map(|x| {
            let lit = date_value(&x, date_kind);
            let on = listed.iter().any(|y| same(&lit, y)) != exclude;
            (x, on)
        })
        .collect();
    for y in &listed {
        if !out.iter().any(|(x, _)| same(&date_value(x, date_kind), y)) && out.len() < VALUE_ROWS * 2 {
            out.push((y.clone(), !exclude));
        }
    }
    out
}

/// The `filter_values` step of a filter menu, or none when every value is ticked (nothing to
/// filter) or none is. The shorter list is written: the values left out when the list is
/// complete and they are fewer, else the values kept.
pub fn filter_step(f: &FilterMenu) -> Option<Value> {
    let Some(Ok(values)) = &f.values else {
        return None;
    };
    let kept: Vec<&Value> = values.iter().filter(|x| x.1).map(|x| &x.0).collect();
    let out: Vec<&Value> = values.iter().filter(|x| !x.1).map(|x| &x.0).collect();
    if kept.is_empty() || out.is_empty() {
        return None;
    }
    let exclude = !f.incomplete && out.len() < kept.len();
    let list: Vec<Value> = if exclude { out } else { kept }
        .into_iter()
        .map(|v| date_value(v, f.date_kind.as_deref()))
        .collect();
    Some(json!({"kind": "filter_values", "column": f.column, "values": list, "exclude": exclude}))
}

/// The `date_kind` `query.preview` gives column `column`.
fn date_kind_of(v: &Value, column: &str) -> Option<String> {
    v.get("columns")?
        .as_array()?
        .iter()
        .find(|c| c.get("name").and_then(Value::as_str) == Some(column))?
        .get("date_kind")?
        .as_str()
        .map(str::to_string)
}

/// Every column's `date_kind` in a `query.preview` answer.
fn date_kinds(v: &Value) -> Vec<(String, String)> {
    let columns = v.get("columns").and_then(Value::as_array);
    columns
        .into_iter()
        .flatten()
        .filter_map(|c| Some((s(c, "name"), c.get("date_kind")?.as_str()?.to_string())))
        .collect()
}

/// A preview value of a date/time column as `query.apply_step` takes it: `{"date": "Y-M-D"}`
/// or `{"datetime": "Y-M-DTh:m:s"}` (the preview writes `2024-01-31` or `2024-01-31T10:30:00`).
pub fn date_value(v: &Value, kind: Option<&str>) -> Value {
    let (Some(text), Some(kind)) = (v.as_str(), kind) else {
        return v.clone();
    };
    match kind {
        "date" => json!({"date": text.get(..10).unwrap_or(text)}),
        "datetime" if text.len() == 10 => json!({"datetime": format!("{text}T00:00:00")}),
        "datetime" => json!({"datetime": text}),
        _ => v.clone(),
    }
}

/// Opens column `column`'s filter menu and reads its values at the step shown.
pub fn open_filter(app: &mut App, column: &str) {
    if let Some(e) = app.cmd.pq.as_mut() {
        e.editing = None;
    }
    filter_at(app, column, None, None);
}

/// Opens column `column`'s filter menu with its values read at step `at` (default the step
/// shown), ticked as `settings` (a value-list filter's, the gear) else all.
fn filter_at(app: &mut App, column: &str, at: Option<String>, settings: Option<Value>) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let (Some(qi), Some(step)) = (e.selected, at.or_else(|| e.step.clone())) else {
        return;
    };
    let Some(q) = e.queries.get(qi) else { return };
    let ty = column_type(e, column);
    let listed = lists_values(&ty) || ty == "dateTime";
    let draft = q.draft.clone();
    e.form = None;
    e.filter = Some(FilterMenu {
        column: column.to_string(),
        ty,
        values: if listed { None } else { Some(Ok(Vec::new())) },
        incomplete: false,
        search: String::new(),
        date_kind: None,
    });
    if !listed {
        return;
    }
    let g = e.generation;
    let Some(q) = e.queries.get(qi) else { return };
    let p = with_drafts(
        e,
        qi,
        eval_params(
            e,
            q,
            json!({"expression": draft, "step": step, "limit": VALUE_ROWS}),
        ),
    );
    app.run(
        Call {
            id: PREVIEW,
            params: p,
        },
        Then::Pq(Step::Values(g, qi, column.to_string(), settings)),
    );
}

/// Home › Export results: every row of the selected query, as the window has it, to a CSV file
/// (`query.export`). On the desktop the Save dialog picks the file; in the browser it is written
/// in the server workspace under the query's name, then downloaded. Started when `go`; the Save
/// dialog's file is taken on the frame it is chosen (every frame while the editor is open).
fn export_results(app: &mut App, go: bool) {
    let Some(e) = app.cmd.pq.as_ref() else { return };
    let Some(qi) = e.selected else { return };
    let Some(q) = e.queries.get(qi) else { return };
    let file = format!("{}.csv", crate::export_dialog::stem(&q.name));
    let (out, then) = if app.shell.pick_save.is_some() {
        let title = app.lang.t("Export results", "Exporter les résultats");
        // the answer belongs to the query it was asked for
        let key = egui::Id::unique(("pq.export", qi));
        match app.pick_save_at(key, go, title, &file, &["csv"]) {
            Some(p) => (p.display().to_string(), Then::Output(EXPORT_OUTPUT)),
            None => return,
        }
    } else if !go {
        return;
    } else if app.shell.download.is_some() {
        (file.clone(), Then::Download(EXPORT_OUTPUT, file))
    } else {
        (file, Then::Output(EXPORT_OUTPUT))
    };
    let p = with_drafts(
        e,
        qi,
        eval_params(e, q, json!({"expression": q.draft, "out": out})),
    );
    app.run(
        Call {
            id: EXPORT,
            params: p,
        },
        then,
    );
}

/// The answer of Export results, while it is the last output.
fn exported(app: &App) -> Option<Option<Result<Value, String>>> {
    match &app.output {
        Some((id, r)) if *id == EXPORT_OUTPUT => Some(r.clone()),
        _ => None,
    }
}

/// The names of the window's queries (`query.new` and `query.rename` keep them unique).
fn names(e: &Editor) -> Vec<String> {
    e.queries.iter().map(|q| q.name.clone()).collect()
}

/// New source › Blank query, Duplicate or Reference (`kind`) of the selected query.
pub fn new_query_of(app: &mut App, kind: &str) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let mut p = json!({"kind": kind, "names": names(e)});
    if kind != "blank" {
        let Some(q) = e.selected.and_then(|i| e.queries.get(i)) else {
            return;
        };
        p["of"] = json!(q.name);
        if kind == "duplicate" {
            p["expression"] = json!(q.draft);
        }
    }
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(Call { id: NEW, params: p }, Then::Pq(Step::New(g)));
}

/// Add as new query: the steps up to the one shown, then the values of `column`, as a new query.
fn column_query(app: &mut App, column: &str) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(q) = e.selected.and_then(|i| e.queries.get(i)) else {
        return;
    };
    let p = json!({"kind": "column", "expression": q.draft, "step": e.step, "column": column,
        "names": names(e)});
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(Call { id: NEW, params: p }, Then::Pq(Step::New(g)));
}

/// Detect data type: the types read from the first values of `columns` (none: every column) at
/// the step shown, then the Change type step that gives them.
fn detect_types(app: &mut App, columns: &[String]) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(qi) = e.selected else { return };
    let Some(q) = e.queries.get(qi) else { return };
    let mut p = json!({"expression": q.draft, "step": e.step});
    if !columns.is_empty() {
        p["columns"] = json!(columns);
    }
    let p = with_drafts(e, qi, eval_params(e, q, p));
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(
        Call {
            id: DETECT_TYPES,
            params: p,
        },
        Then::Pq(Step::Detected(g)),
    );
}

/// A step's Extract previous: the steps before `step` become a new query, which the selected
/// query then reads.
fn extract_previous(app: &mut App, step: &str) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(qi) = e.selected else { return };
    let Some(q) = e.queries.get(qi) else { return };
    let p = json!({"expression": q.draft, "step": step, "names": names(e)});
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(
        Call {
            id: EXTRACT,
            params: p,
        },
        Then::Pq(Step::Extract(g, qi)),
    );
}

/// A query's Create function: a new function query, not loaded, whose parameters are the
/// parameters the selected query reads (the window's drafts first).
fn create_function(app: &mut App) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(q) = e.selected.and_then(|i| e.queries.get(i)) else {
        return;
    };
    let drafts: Vec<Value> = e
        .queries
        .iter()
        .map(|q| json!({"name": q.name, "expression": q.draft}))
        .collect();
    let p = json!({"expression": q.draft, "of": q.name, "names": names(e), "queries": drafts});
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(
        Call {
            id: CREATE_FUNCTION,
            params: p,
        },
        Then::Pq(Step::NewUnloaded(g)),
    );
}

/// Renames the selected query to `new_name`, the drafts that read it following.
pub fn rename_query(app: &mut App, new_name: &str) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(qi) = e.selected else { return };
    let Some(q) = e.queries.get(qi) else { return };
    let drafts: Vec<Value> = e
        .queries
        .iter()
        .map(|q| json!({"name": q.name, "expression": q.draft}))
        .collect();
    let p = json!({"name": q.name, "new_name": new_name, "queries": drafts});
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(
        Call {
            id: RENAME,
            params: p,
        },
        Then::Pq(Step::Rename(g, qi, new_name.to_string())),
    );
}

/// Deletes query `qi` from the window (Close & Apply deletes it from the model).
pub fn delete_query(app: &mut App, qi: usize) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    if qi >= e.queries.len() {
        return;
    }
    let q = e.queries.remove(qi);
    e.previews.removed(qi);
    if let Some(m) = q.model_name {
        e.removed.push(m);
    }
    e.confirm = None;
    e.renaming = None;
    e.filter = None;
    e.advanced = None;
    if e.queries.is_empty() {
        e.selected = None;
        e.step = None;
        e.preview = None;
        e.error_context = None;
        e.error_counts.clear();
        e.formula.clear();
        e.columns.clear();
        return;
    }
    let next = match e.selected {
        Some(s) if s > qi => s.saturating_sub(1),
        Some(s) if s == qi => qi.min(e.queries.len().saturating_sub(1)),
        Some(s) => s,
        None => 0,
    };
    // older answers name the old indexes
    e.generation = e.generation.wrapping_add(1);
    e.busy = false;
    e.selected = None;
    select_query(app, next);
}

/// Advanced editor › Done: the text checked, taken as the draft when it parses.
pub fn advanced_done(app: &mut App) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let (Some(qi), Some(text)) = (e.selected, e.advanced.clone()) else {
        return;
    };
    if e.queries.get(qi).is_some_and(|q| q.draft == text) {
        e.advanced = None;
        e.problem = None;
        return;
    }
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(
        Call {
            id: STEPS,
            params: json!({"expression": text}),
        },
        Then::Pq(Step::Advanced(g, qi)),
    );
}

/// Steps read for query `qi`: show `step` (default the last one); its folding indicators read
/// again when `folding` (not after a rename, which keeps them).
fn took_steps(app: &mut App, qi: usize, v: &Value, step: Option<String>, folding: bool) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let rows = step_rows(v);
    let step = step
        .filter(|n| rows.iter().any(|r| &r.name == n))
        .or_else(|| v.get("result_step").and_then(Value::as_str).map(str::to_string))
        .or_else(|| rows.last().map(|r| r.name.clone()));
    if let Some(q) = e.queries.get_mut(qi) {
        q.steps = Some(rows);
        q.function = is_function(v);
        q.connectors = v
            .get("connectors")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
    }
    // the previews of the steps above a change stay; those of the steps it changed go
    let keys = preview_keys(e, qi);
    e.previews.keep_only(qi, &keys);
    if e.selected == Some(qi)
        && let Some(st) = step
    {
        select_step(app, &st);
    }
    if folding {
        read_folding(app, qi);
    }
}

/// The keys of query `qi`'s steps' previews, in step order (none before its steps are read): a
/// hash of what the step's evaluation reads, the steps up to it (names and M), the folder file
/// functions may read, the connectors and the drafts of the window's other queries. A step whose
/// key is the same gives the same rows.
fn preview_keys(e: &Editor, qi: usize) -> Vec<u64> {
    use std::hash::{Hash, Hasher};
    let Some(q) = e.queries.get(qi) else {
        return Vec::new();
    };
    let Some(rows) = &q.steps else {
        return Vec::new();
    };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    e.data_root.hash(&mut h);
    q.connectors.hash(&mut h);
    // the drafts a preview sends (`with_drafts`), in name order: moving a query changes nothing
    let mut drafts: Vec<(&str, &str)> = e
        .queries
        .iter()
        .enumerate()
        .filter(|(i, x)| *i != qi && (x.changed() || x.renamed()))
        .map(|(_, x)| (x.name.as_str(), x.draft.as_str()))
        .collect();
    drafts.sort_unstable();
    drafts.hash(&mut h);
    rows.iter()
        .map(|r| {
            r.name.hash(&mut h);
            r.expression.hash(&mut h);
            h.finish()
        })
        .collect()
}

/// The key of query `qi`'s preview at step `name` ([`preview_keys`]).
fn preview_key(e: &Editor, qi: usize, name: &str) -> Option<u64> {
    let at = e
        .queries
        .get(qi)?
        .steps
        .as_ref()?
        .iter()
        .position(|r| r.name == name)?;
    preview_keys(e, qi).get(at).copied()
}

/// Every query's preview keys ([`preview_keys`]), by query.
fn all_preview_keys(e: &Editor) -> Vec<Vec<u64>> {
    (0..e.queries.len()).map(|i| preview_keys(e, i)).collect()
}

/// An edit that changes no evaluation (a step or a query renamed) was taken: the previews kept
/// under the keys of `before` (every query's, [`all_preview_keys`], before the edit) move to the
/// keys of the same steps now.
fn carry_previews(e: &mut Editor, before: &[Vec<u64>]) {
    let after = all_preview_keys(e);
    let moves: Vec<(u64, u64)> = before
        .iter()
        .zip(&after)
        .filter(|(b, a)| b.len() == a.len())
        .flat_map(|(b, a)| b.iter().copied().zip(a.iter().copied()))
        .filter(|(b, a)| b != a)
        .collect();
    e.previews.rekey(&moves);
}

/// Shows a `query.preview` answer of the step shown.
pub(crate) fn show_preview(e: &mut Editor, r: Result<Value, String>, l: Lang) {
    e.said = None;
    e.date_kinds = r.as_ref().map(date_kinds).unwrap_or_default();
    let (preview, context, counts) = explained_preview(r, l);
    e.preview = Some(preview);
    e.error_context = context;
    e.error_counts = counts;
}

/// Whether the step shown reads a file no allowed folder holds.
fn needs_files(e: &Editor) -> bool {
    matches!(&e.preview, Some(Err(err)) if crate::file_access::blocked(err))
}

/// Allows the queries of the window the files of `folder`, then shows the step again.
pub fn allow_folder(app: &mut App, folder: String) {
    if let Some(e) = app.cmd.pq.as_mut() {
        e.data_root = Some(folder.clone());
        app.cmd.folder_allowed = Some((crate::data_age::report(app), folder));
        refresh_preview(app);
    }
}

/// Says `error` in the window, when it is open.
pub(crate) fn problem(app: &mut App, error: &str) {
    let l = app.lang;
    if let Some(e) = app.cmd.pq.as_mut() {
        e.problem = Some(clip(&crate::engine_words::said(l, error), 800));
    }
}

/// Shows the preview of the step shown: the one already read when its key is kept, else read,
/// once the preview being read answers ([`Editor::queued`]).
pub(crate) fn read_preview(app: &mut App) {
    let l = app.lang;
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let (Some(qi), Some(name)) = (e.selected, e.step.clone()) else {
        return;
    };
    let key = preview_key(e, qi, &name);
    if let Some(v) = key.and_then(|k| e.previews.get(k)) {
        e.queued = false;
        show_preview(e, Ok(v), l);
        return;
    }
    if e.reading {
        e.queued = true;
        // the preview being read is of another step: stopped, so the one shown is read sooner
        if let Some((tag, at, step)) = &e.reading_call
            && (*at != qi || *step != name)
        {
            let tag = *tag;
            app.cancel_call(tag);
        }
        return;
    }
    let Some(q) = e.queries.get(qi) else { return };
    let mut asked =
        json!({"expression": q.draft, "step": name, "limit": PREVIEW_ROWS, "scalar": true, "explain": true});
    // the query's name, for the diagnostics recorded
    if e.recording.running {
        asked["of"] = json!(q.name);
    }
    if std::mem::take(&mut e.refresh_kept) {
        asked["refresh"] = json!(true);
    }
    let Some(q) = e.queries.get(qi) else { return };
    let p = with_drafts(e, qi, eval_params(e, q, asked));
    let g = e.generation;
    let sent = app.run(
        Call {
            id: PREVIEW,
            params: p,
        },
        Then::Pq(Step::Preview(g, qi, name.clone(), key)),
    );
    let tag = app.last_tag();
    if let Some(e) = app.cmd.pq.as_mut() {
        e.reading = sent;
        e.reading_call = sent.then_some((tag, qi, name));
    }
}

/// The preview of query `qi` at `step` with the formula being typed: the query's text is that of
/// `answer` (`query.edit_step`), the rest as for the step's own preview.
pub(crate) fn live_params(e: &Editor, qi: usize, step: &str, answer: &Value) -> Option<Value> {
    let q = e.queries.get(qi)?;
    let asked = json!({"expression": s(answer, "expression"), "step": step, "limit": PREVIEW_ROWS,
        "scalar": true, "explain": true});
    Some(with_drafts(e, qi, eval_params(e, q, asked)))
}

/// Home › Refresh preview: the previews kept are forgotten and the step shown read again from
/// its sources (a file changed since).
pub fn refresh_preview(app: &mut App) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    e.previews.clear();
    // and the step tables the session kept: every step is read again from its sources
    e.refresh_kept = true;
    if let Some(name) = e.step.clone() {
        select_step(app, &name);
    }
}

/// Renames the step shown to `new_name` (`query.edit_step {new_name}`): no step is evaluated
/// again, its preview and folding indicators follow the new name.
pub fn rename_step(app: &mut App, new_name: &str) {
    let Some(step) = app.cmd.pq.as_ref().and_then(|e| e.step.clone()) else {
        return;
    };
    let sent = edit_sent(app, EDIT_STEP, json!({"step": step, "new_name": new_name}));
    if sent && let Some(e) = app.cmd.pq.as_mut() {
        e.carry = Some(e.generation);
    }
}

/// Shows query `i`: its steps (read once), then its last step.
pub fn select_query(app: &mut App, i: usize) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(q) = e.queries.get(i) else { return };
    e.selected = Some(i);
    e.columns.clear();
    e.form = None;
    e.filter = None;
    e.advanced = None;
    e.renaming = None;
    e.rename = None;
    e.problem = None;
    e.preview = None;
    e.error_context = None;
    e.error_counts.clear();
    e.profiled = None;
    e.diffed = None;
    e.step = None;
    e.formula.clear();
    if let Some(rows) = &q.steps {
        if let Some(last) = rows.last().map(|r| r.name.clone()) {
            select_step(app, &last);
        }
        return;
    }
    let draft = q.draft.clone();
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    let g = e.generation;
    app.run(
        Call {
            id: STEPS,
            params: json!({"expression": draft}),
        },
        Then::Pq(Step::Steps(g, i)),
    );
}

/// Shows step `name` of the selected query: the formula bar and the preview at it.
pub fn select_step(app: &mut App, name: &str) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let Some(qi) = e.selected else { return };
    let Some(q) = e.queries.get(qi) else { return };
    let formula = q
        .steps
        .as_ref()
        .and_then(|rows| rows.iter().find(|r| r.name == name))
        .map(|r| r.expression.clone())
        .unwrap_or_default();
    e.step = Some(name.to_string());
    e.formula = formula;
    e.live.shown = false;
    e.preview = None;
    e.error_context = None;
    e.error_counts.clear();
    e.rename = None;
    e.filter = None;
    read_preview(app);
    refresh_profile(app);
    refresh_step_diff(app);
}

/// The step settings gear: step `step`'s form, filled with the settings that wrote it; OK
/// writes the step anew (`query.edit_step {settings}`).
pub fn step_settings(app: &mut App, step: &str, l: Lang) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let rows = e
        .selected
        .and_then(|i| e.queries.get(i))
        .and_then(|q| q.steps.as_ref());
    let at = rows.and_then(|rows| rows.iter().position(|r| r.name == step));
    let row = at.and_then(|i| rows?.get(i));
    let settings = row.and_then(|r| r.settings.clone());
    // the step its settings read, else the one before it
    let input = row.and_then(|r| r.input.clone()).or_else(|| {
        let before = at?.checked_sub(1)?;
        Some(rows?.get(before)?.name.clone())
    });
    // a value-list filter reopens its column's filter menu, its values read where the step reads
    if let Some(v) = settings
        .as_ref()
        .filter(|v| v.get("kind").and_then(Value::as_str) == Some("filter_values"))
        && let Some(column) = v.get("column").and_then(Value::as_str)
    {
        let column = column.to_string();
        let v = v.clone();
        e.form = None;
        e.problem = None;
        filter_at(app, &column, input, Some(v));
        if let Some(e) = app.cmd.pq.as_mut() {
            e.editing = Some(step.to_string());
        }
        return;
    }
    let Some((form, columns)) = settings
        .as_ref()
        .and_then(|v| crate::pq_tabs::settings_form(v, l))
    else {
        return;
    };
    let choose = matches!(form, Form::Choose { .. });
    let invoke = matches!(form, Form::Invoke(_));
    e.form = Some(form);
    e.editing = Some(step.to_string());
    if !columns.is_empty() {
        e.columns = columns;
    }
    e.filter = None;
    e.problem = None;
    if choose {
        read_choose(app, input);
    }
    if invoke {
        read_functions(app);
    }
}

/// Reads Choose columns' columns at step `at` (the step a `keep_columns` step reads).
fn read_choose(app: &mut App, at: Option<String>) {
    let Some(e) = app.cmd.pq.as_ref() else { return };
    let Some(qi) = e.selected else { return };
    let Some(q) = e.queries.get(qi) else { return };
    let Some(at) = at else { return };
    let p = with_drafts(
        e,
        qi,
        eval_params(e, q, json!({"expression": q.draft, "step": at, "limit": 1})),
    );
    let g = e.generation;
    app.run(
        Call {
            id: PREVIEW,
            params: p,
        },
        Then::Pq(Step::ChooseNames(g, qi)),
    );
}

/// Runs one of the step commands on the selected query's draft.
pub(crate) fn edit(app: &mut App, id: &'static str, params: Value) {
    edit_sent(app, id, params);
}

/// [`edit`]; whether the command was sent.
fn edit_sent(app: &mut App, id: &'static str, mut params: Value) -> bool {
    let Some(e) = app.cmd.pq.as_mut() else {
        return false;
    };
    let Some(qi) = e.selected else { return false };
    let Some(q) = e.queries.get(qi) else {
        return false;
    };
    params["expression"] = json!(q.draft);
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(Call { id, params }, Then::Pq(Step::Edit(g, qi)))
}

/// Adds the step of transform `step` (`{kind, …}`) after the step shown.
pub fn transform(app: &mut App, step: Value) {
    if let Some(e) = app.cmd.pq.as_mut()
        && let Some(merged) = retyped(e, &step)
    {
        e.confirm = Some(Confirm::ChangeType { step, merged });
        return;
    }
    add_step(app, step);
}

/// The settings of the step shown with the types of `step`, when both give a type to one column: a text read as a
/// whole number, then as a decimal one, has lost its decimals already (gap G618).
fn retyped(e: &Editor, step: &Value) -> Option<Value> {
    let types = |v: &Value| v.get("kind").and_then(Value::as_str) == Some("change_type");
    let columns = |v: &Value| v.get("columns").and_then(Value::as_array).cloned();
    let name = e.step.as_deref()?;
    let rows = e.queries.get(e.selected?)?.steps.as_ref()?;
    let shown = rows.iter().find(|r| r.name == name)?.settings.as_ref()?;
    // (texts of another country are read by a step of their own)
    if !types(step) || !types(shown) || step.get("culture") != shown.get("culture") {
        return None;
    }
    let (new, mut all) = (columns(step)?, columns(shown)?);
    let mut same = false;
    for c in new {
        match all.iter_mut().find(|x| x.get("column") == c.get("column")) {
            Some(x) => {
                same = true;
                *x = c;
            }
            None => all.push(c),
        }
    }
    let mut merged = shown.clone();
    merged["columns"] = Value::Array(all);
    same.then_some(merged)
}

/// Adds `step` after the step shown (`query.apply_step`).
fn add_step(app: &mut App, step: Value) {
    let after = app.cmd.pq.as_ref().and_then(|e| e.step.clone());
    let mut p = json!({"step": step});
    // the step named in the window's language (BIcraft's own French names)
    if app.lang == Lang::Fr {
        p["ui_language"] = json!("fr");
    }
    if let Some(a) = after {
        p["after"] = json!(a);
    }
    edit(app, APPLY_STEP, p);
}

/// The `query.apply` call of the changed queries (none when nothing changed).
pub fn apply_call(app: &App) -> Option<Call> {
    let e = app.cmd.pq.as_ref()?;
    let queries: Vec<Value> = e
        .queries
        .iter()
        .filter(|q| q.changed())
        .map(|q| match (&q.function_of, &q.original) {
            // a new function made by Create function is tied to its sample
            (Some(of), None) => json!({"name": q.name, "expression": q.draft, "function_of": of}),
            // it followed its sample here: it stays tied to it
            (Some(of), Some(read)) if !e.clash => json!({"name": q.name, "expression": q.draft,
                "function_of": of, "expected_expression": read}),
            (Some(of), _) => json!({"name": q.name, "expression": q.draft, "function_of": of}),
            (_, Some(read)) if !e.clash => {
                json!({"name": q.name, "expression": q.draft, "expected_expression": read})
            }
            _ => json!({"name": q.name, "expression": q.draft}),
        })
        .collect();
    let renamed: Vec<Value> = e
        .queries
        .iter()
        .filter(|q| q.renamed())
        .filter_map(|q| {
            q.model_name
                .as_ref()
                .map(|m| json!({"name": m, "new_name": q.name}))
        })
        .collect();
    let moves: Vec<Value> = e
        .queries
        .iter()
        .filter(|q| q.regrouped())
        .map(|q| json!({"name": q.name, "group": q.group}))
        .collect();
    let loads: Vec<Value> = e
        .queries
        .iter()
        .filter(|q| q.load_changed())
        .map(|q| json!({"name": q.name, "load": q.load}))
        .collect();
    // a query that is not loaded takes no part in a refresh: its flag is not written
    let includes: Vec<Value> = e
        .queries
        .iter()
        .filter(|q| q.include_changed() && q.load)
        .map(|q| json!({"name": q.name, "include": q.include}))
        .collect();
    let descriptions: Vec<Value> = e
        .queries
        .iter()
        .filter(|q| q.description_changed())
        .map(|q| {
            let d = q.description.trim();
            json!({"name": q.name, "description": if d.is_empty() { Value::Null } else { json!(d) }})
        })
        .collect();
    if queries.is_empty()
        && renamed.is_empty()
        && e.removed.is_empty()
        && e.group_ops.is_empty()
        && moves.is_empty()
        && loads.is_empty()
        && includes.is_empty()
        && descriptions.is_empty()
        && !e.reordered
    {
        return None;
    }
    let mut p = json!({"queries": queries});
    if !renamed.is_empty() {
        p["renamed"] = json!(renamed);
    }
    if !e.group_ops.is_empty() {
        p["groups"] = json!(e.group_ops);
    }
    if !moves.is_empty() {
        p["moves"] = json!(moves);
    }
    if !loads.is_empty() {
        p["loads"] = json!(loads);
    }
    if !includes.is_empty() {
        p["includes"] = json!(includes);
    }
    if !e.removed.is_empty() {
        p["removed"] = json!(e.removed);
    }
    if !descriptions.is_empty() {
        p["descriptions"] = json!(descriptions);
    }
    if e.reordered {
        p["order"] = json!(names(e));
    }
    if let Some(r) = &e.data_root {
        p["data_root"] = json!(r);
    }
    // the sources the window's previews read
    let connectors: BTreeSet<&String> = e.queries.iter().flat_map(|q| &q.connectors).collect();
    if !connectors.is_empty() {
        p["allow_connectors"] = json!(connectors);
    }
    Some(Call { id: APPLY, params: p })
}

/// The tables whose rows Close & Apply left to read, by the names they have now, and what their
/// refresh is given.
fn loaded_queries(e: &Editor) -> (Vec<String>, Value) {
    // a query that is not loaded may feed any of the others
    let shared = e.queries.iter().any(|q| !q.load && q.changed());
    let changed: Vec<&Query> = e
        .queries
        .iter()
        .filter(|q| q.load && !q.function && (shared || q.changed() || q.load_changed()))
        .collect();
    let mut from = json!({});
    if let Some(r) = &e.data_root {
        from["data_root"] = json!(r);
    }
    let connectors: BTreeSet<&String> = changed.iter().flat_map(|q| &q.connectors).collect();
    if !connectors.is_empty() {
        from["allow_connectors"] = json!(connectors);
    }
    (changed.iter().map(|q| q.name.clone()).collect(), from)
}

/// Close & Apply.
pub fn close_and_apply(app: &mut App) {
    let Some(c) = apply_call(app) else {
        app.cmd.pq = None;
        return;
    };
    let Some(e) = app.cmd.pq.as_mut() else { return };
    e.generation = e.generation.wrapping_add(1);
    e.busy = true;
    e.problem = None;
    let g = e.generation;
    app.run(c, Then::Pq(Step::Apply(g)));
}

/// The data type of preview column `name`.
fn column_type(e: &Editor, name: &str) -> String {
    match &e.preview {
        Some(Ok(p)) => p
            .columns
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, t)| t.clone())
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// A value typed in a form, read for a column of type `ty`: a number for numeric columns, true
/// or false for logical ones, else text; nothing typed is null.
pub fn typed_value(text: &str, ty: &str) -> Value {
    if text.is_empty() {
        return Value::Null;
    }
    match ty {
        "int64" | "double" | "decimal" => match text.trim().replace(',', ".").parse::<f64>() {
            Ok(n) if n.is_finite() => json!(n),
            _ => json!(text),
        },
        "boolean" => match text.trim().to_lowercase().as_str() {
            "true" | "vrai" => json!(true),
            "false" | "faux" => json!(false),
            _ => json!(text),
        },
        _ => json!(text),
    }
}

/// What a click asks for (applied after drawing).
enum Act {
    /// The step shown gets these settings: its types with the one just picked.
    Retype(Value),
    /// The step is added after the one shown, without asking.
    Add(Value),
    /// The folder of the report's files is allowed.
    AllowFiles,
    /// Large results of the workspace that the preview's error names.
    AllowLarge(String),
    /// View › Go to column: the column picked and scrolled to.
    GoTo(String),
    /// Copy these columns of the rows shown, with their names.
    Copy(Vec<String>),
    /// Detect data type of these columns (none: every column).
    Detect(Vec<String>),
    /// Add as new query: the column's values.
    ColumnQuery(String),
    Query(usize),
    Step(String),
    Run(Value),
    Form(Form),
    SubmitForm,
    CancelForm,
    /// Combine files: the example read with what is picked.
    ReadCombine,
    Formula,
    Rename(String),
    Remove(String),
    /// Delete until end: the step and every step after it.
    RemoveUntilEnd(String),
    /// Move up (`up`) or Move down (`down`).
    Move(String, &'static str),
    /// Extract previous: the steps before this one become a new query.
    Extract(String),
    /// Convert to parameter (`true`) or Convert to query of the selected query.
    Convert(bool),
    /// Create function from the selected query.
    CreateFunction,
    InsertAfter,
    CloseApply,
    Discard,
    /// Close: asks first when there are changes.
    AskClose,
    Advanced,
    AdvancedDone,
    /// Format the Advanced editor's text (`true`) or the formula.
    Format(bool),
    Filter(String),
    FilterOk,
    /// Blank query, duplicate or reference.
    NewQuery(&'static str),
    /// Shows the selected query's rename field.
    StartRename,
    /// Shows the rename field of the step shown (a step's menu).
    StartStepRename,
    RenameQuery(String),
    AskDelete(usize),
    Delete(usize),
    /// View native query of the step.
    Native(String),
    CloseNative,
    /// Column from examples: look for the formula of what is typed.
    FindFormula,
    /// Start, stop or read the session's query diagnostics (the command).
    Recording(&'static str),
    CloseRecording,
    /// Diagnose step.
    Diagnose(String),
    CloseDiagnosis,
    Tab(EditorTab),
    /// View › Column quality, Column distribution, Column profile, entire data set.
    Toggle(Toggle),
    /// The picked columns changed: the column profile follows.
    Reprofile,
    /// View › Query dependencies.
    Dependencies,
    /// The step settings gear of a step.
    Settings(String),
    /// Home › Export results: the selected query's rows to a CSV file.
    Export,
    /// Opens the group name field.
    GroupField(GroupEdit),
    GroupDone,
    GroupCancel,
    /// Deletes a query group (its queries move up a level).
    RemoveGroup(String),
    /// Moves query `n` to a group (`None`: out of every group).
    MoveTo(usize, Option<String>),
    /// Enable load of query `n`.
    SetLoad(usize, bool),
    /// Include in report refresh of a query on or off.
    SetInclude(usize, bool),
    /// Expand's Load more: the names of more of the column's values.
    ExpandMore(String),
    /// Moves a query group to this place among its sibling groups.
    OrderGroup(String, usize),
    /// Move up (`true`) or Move down of query `n` among its group's queries.
    MoveQuery(usize, bool),
    /// Opens query `n`'s Properties.
    Props(usize),
    PropsOk,
    /// Opens a step's Properties.
    StepProps(String),
    StepPropsOk,
    /// Ctrl+V in the queries list: a new query of the text pasted.
    Paste(String),
    /// The queries menu's Paste: the shell reads the clipboard.
    PasteMenu,
    /// Home › Refresh preview: the step shown read again, the previews kept forgotten.
    RefreshPreview,
}

impl Act {
    fn of(a: crate::pq_tabs::TabAct) -> Self {
        match a {
            crate::pq_tabs::TabAct::Run(v) => Act::Run(v),
            crate::pq_tabs::TabAct::Form(f) => Act::Form(f),
            crate::pq_tabs::TabAct::Detect(c) => Act::Detect(c),
        }
    }
}

/// The View tab's profiling switches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Quality,
    Distribution,
    Profile,
    Full,
    StepDiff,
    /// The window's look: the steps' pane, the formula bar, the preview's font and its marks.
    Settings,
    FormulaBar,
    Monospaced,
    Whitespace,
}

/// Turns one of the View tab's profiling switches on or off, and reads the profile again.
pub fn toggle(app: &mut App, which: Toggle) {
    let Some(e) = app.cmd.pq.as_mut() else { return };
    let look = &mut e.look;
    let on = match which {
        Toggle::Settings => Some(&mut look.settings),
        Toggle::FormulaBar => Some(&mut look.formula_bar),
        Toggle::Monospaced => Some(&mut look.monospaced),
        Toggle::Whitespace => Some(&mut look.whitespace),
        _ => None,
    };
    if let Some(on) = on {
        *on = !*on;
        app.prefs.pq_look = e.look;
        app.save_prefs();
        return;
    }
    match which {
        Toggle::Quality => e.quality = !e.quality,
        Toggle::Distribution => e.distribution = !e.distribution,
        Toggle::Profile => e.profile = !e.profile,
        Toggle::Full => e.full = !e.full,
        Toggle::StepDiff => {
            e.step_diff = !e.step_diff;
            refresh_step_diff(app);
            return;
        }
        // (the window's look, above)
        Toggle::Settings | Toggle::FormulaBar | Toggle::Monospaced | Toggle::Whitespace => return,
    }
    refresh_profile(app);
}

/// The step `{kind, …}` of the open form, or why it cannot run.
fn form_step(e: &Editor, f: &Form) -> Result<Value, String> {
    let cols = &e.columns;
    let first = cols.first().cloned().unwrap_or_default();
    Ok(match f {
        Form::Filter { column, op, value } => {
            let (op, _, _) = OPS.get(*op).copied().unwrap_or(OPS[0]);
            let v = typed_value(value, &column_type(e, column));
            json!({"kind": "filter_rows", "column": column, "op": op, "value": v})
        }
        Form::Rename { column, new_name } => {
            json!({"kind": "rename_columns", "renames": [{"column": column, "new_name": new_name}]})
        }
        Form::ChangeType { ty, culture } => {
            let (ty, _, _) = TYPES.get(*ty).copied().unwrap_or(TYPES[0]);
            let c: Vec<Value> = cols.iter().map(|c| json!({"column": c, "type": ty})).collect();
            let mut step = json!({"kind": "change_type", "columns": c});
            if let Some(culture) = culture {
                step["culture"] = json!(culture);
            }
            step
        }
        Form::Replace { find, replace } => {
            let ty = column_type(e, &first);
            json!({"kind": "replace_values", "columns": cols, "find": typed_value(find, &ty),
                "replace": typed_value(replace, &ty)})
        }
        Form::Group { aggs } => {
            let mut out = Vec::with_capacity(aggs.len());
            for a in aggs {
                let (op, _, _) = AGGS.get(a.op).copied().unwrap_or(AGGS[0]);
                let mut v = json!({"name": a.name, "op": op});
                if !a.column.is_empty() {
                    v["column"] = json!(a.column);
                }
                out.push(v);
            }
            json!({"kind": "group_by", "keys": cols, "aggregations": out})
        }
        Form::Merge {
            other,
            key,
            other_key,
            join,
        } => {
            let (join, _, _) = JOINS.get(*join).copied().unwrap_or(JOINS[0]);
            json!({"kind": "merge", "other": other, "keys": [key], "other_keys": [other_key],
                "join": join, "column": other})
        }
        Form::Append { other } => json!({"kind": "append", "others": [other]}),
        Form::Expand {
            column,
            names,
            prefix,
            record,
            ..
        } => {
            let picked: Vec<&str> = match names {
                Some(Ok(list)) => list.iter().filter(|x| x.1).map(|x| x.0.as_str()).collect(),
                _ => Vec::new(),
            };
            if picked.is_empty() {
                return Err("columns".into());
            }
            json!({"kind": "expand", "column": column, "columns": picked, "prefix": prefix,
                "record": record})
        }
        Form::Pivot { values, agg } => {
            let agg = if *agg == 0 {
                "none"
            } else {
                AGGS.get(agg.saturating_sub(1)).map_or("none", |a| a.0)
            };
            json!({"kind": "pivot", "column": first, "values": values, "aggregate": agg})
        }
        Form::Custom { name, formula, ty } => {
            let mut v = json!({"kind": "add_column", "name": name, "formula": formula});
            if let Some(t) = ty.checked_sub(1).and_then(|i| TYPES.get(i)) {
                v["type"] = json!(t.0);
            }
            v
        }
        Form::Choose { names, kept } => {
            let Some(Ok(list)) = names else {
                return Err("columns".into());
            };
            let on = |n: &String| list.iter().any(|x| x.0 == *n && x.1);
            // the columns kept stay in their order; a column ticked anew follows, in the list's
            let mut columns: Vec<&String> = kept.iter().filter(|n| on(n)).collect();
            columns.extend(list.iter().filter(|x| x.1 && !kept.contains(&x.0)).map(|x| &x.0));
            if columns.is_empty() {
                return Err("columns".into());
            }
            json!({"kind": "keep_columns", "columns": columns})
        }
        Form::Params { step, fields, .. } => {
            let mut step = step.clone();
            let ty = column_type(e, &first);
            for f in fields {
                let t = f.value.trim();
                let v = match f.kind {
                    FieldKind::Text => json!(f.value),
                    FieldKind::Count => json!(t.parse::<u64>().map_err(|_| f.en.to_string())?),
                    FieldKind::Int => json!(t.parse::<i64>().map_err(|_| f.en.to_string())?),
                    FieldKind::Number => match t.replace(',', ".").parse::<f64>() {
                        Ok(n) if n.is_finite() => json!(n),
                        _ => return Err(f.en.to_string()),
                    },
                    FieldKind::Positions => {
                        json!(crate::pq_columns::positions(t).ok_or_else(|| f.en.to_string())?)
                    }
                    FieldKind::Value => typed_value(&f.value, &ty),
                    FieldKind::Choice(_) => match f.value.as_str() {
                        "true" => json!(true),
                        "false" => json!(false),
                        x => json!(x),
                    },
                };
                step[f.key] = v;
            }
            step
        }
        Form::Examples(f) => f.add_step()?,
        Form::Invoke(f) => f.step()?,
        // (its queries are taken as they were written)
        Form::Combine(f) => return Err(f.column.clone()),
        Form::Conditional {
            name,
            rules,
            otherwise,
        } => {
            let mut out = Vec::with_capacity(rules.len());
            for r in rules {
                let (op, _, _) = OPS.get(r.op).copied().unwrap_or(OPS[0]);
                let ty = column_type(e, &r.column);
                let mut rule = json!({"column": r.column, "op": op, "output": r.output.json("")});
                if !op.starts_with("is_") {
                    rule["value"] = r.value.json(&ty);
                }
                out.push(rule);
            }
            json!({"kind": "conditional_column", "name": name, "rules": out,
                "otherwise": otherwise.json("")})
        }
    })
}

/// Draws the open window.
pub fn show(app: &mut App, ctx: &egui::Context) {
    // taken, not copied: it holds every preview read
    let Some(mut e) = app.cmd.pq.take() else { return };
    e.clipboard = app.shell.read_clipboard.is_some();
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let was_inside = e.asks();
    // where no folder can be allowed: who can
    let elsewhere = (!crate::file_access::can_allow(app)).then(|| crate::data_age::elsewhere(app));
    let typing = crate::keyboard::text_had_focus(app, ctx);
    let mut open = true;
    let mut acts = Vec::new();
    let export = exported(app);
    let area = ctx.content_rect();
    let size = egui::vec2(
        (area.width() - 40.0).clamp(560.0, 1400.0),
        (area.height() - 60.0).clamp(340.0, 900.0),
    );
    egui::Window::new(l.t("Power Query editor", "Éditeur Power Query"))
        .id(egui::Id::unique("bicraft-pq-editor"))
        .collapsible(false)
        .resizable(false)
        .fixed_size(size)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            // the main window's band: the tab row, then the ribbon's card
            egui::Frame::NONE
                .fill(t.chrome)
                .corner_radius(10)
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    editor_tabs(ui, &e, l, &mut acts);
                    widgets::ribbon_card(ui, "bicraft-pq-ribbon", l, |ui| match e.tab {
                        EditorTab::Home => ribbon(ui, &e, l, &mut acts),
                        EditorTab::Transform => {
                            let mut more = Vec::new();
                            crate::pq_tabs::transform_ribbon(ui, &e, l, &mut more);
                            acts.extend(more.into_iter().map(Act::of));
                        }
                        EditorTab::AddColumn => {
                            let mut more = Vec::new();
                            crate::pq_tabs::add_column_ribbon(ui, &e, l, &mut more);
                            acts.extend(more.into_iter().map(Act::of));
                        }
                        EditorTab::View => view_ribbon(ui, &e, l, &mut acts),
                        EditorTab::Tools => tools_ribbon(ui, &e, l, &mut acts),
                    });
                });
            if e.advanced.is_none() && e.look.formula_bar {
                formula_bar(ui, &mut e, l, &t, &mut acts);
                crate::pq_live::line(ui, &e, l, &t);
            }
            // the questions, forms and messages scroll rather than push the panes out of the window
            let keep = if e.advanced.is_some() { 220.0 } else { PANES_MIN };
            egui::ScrollArea::vertical()
                .id_salt("bicraft-pq-cards")
                .auto_shrink([false, true])
                .max_height((ui.available_height() - keep).max(64.0))
                .show(ui, |ui| cards_ui(ui, &mut e, &export, l, &t, &mut acts));
            if e.advanced.is_some() {
                advanced_ui(ui, &mut e, l, &t, &mut acts);
                return;
            }
            if let Some(d) = e.deps.as_mut() {
                if crate::pq_deps::show(ui, d, l, &t) == Some(crate::pq_deps::DepsAct::Close) {
                    e.deps = None;
                }
                return;
            }
            // never negative: egui refuses the height (a panic with debug assertions)
            let h = (ui.available_height() - 4.0).max(PANES_MIN);
            // the three panes keep their widths and scroll sideways in a narrow window
            let narrow = ui.available_width() < PANES_NARROW;
            egui::ScrollArea::new([narrow, false])
                .id_salt("bicraft-pq-panes")
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        queries_pane(ui, &mut e, l, &t, h, &mut acts);
                        rule(ui, &t, h);
                        let steps = if e.look.settings { 250.0 } else { 0.0 };
                        let w = (ui.available_width() - steps).max(200.0);
                        ui.vertical(|ui| {
                            ui.set_width(w);
                            ui.set_height(h);
                            preview_ui(ui, &mut e, elsewhere, l, &t, &mut acts);
                        });
                        if e.look.settings {
                            rule(ui, &t, h);
                            steps_pane(ui, &mut e, l, &t, h, &mut acts);
                        }
                    });
                });
        });
    // Escape closes the window as its X does, unless something in it is open
    if !was_inside && !typing && crate::keyboard::escape(ctx) {
        open = false;
    }
    if !open && e.has_changes() {
        // the window's X: asks first
        open = true;
        e.confirm = Some(Confirm::Close);
    }
    app.cmd.pq = if open { Some(e) } else { None };
    let mut export = false;
    for a in acts {
        match a {
            Act::Query(i) => select_query(app, i),
            Act::Step(n) => select_step(app, &n),
            Act::Run(step) => transform(app, step),
            Act::Add(step) => add_step(app, step),
            Act::Retype(settings) => {
                let step = app.cmd.pq.as_ref().and_then(|e| e.step.clone());
                edit(app, EDIT_STEP, json!({"step": step, "settings": settings}));
            }
            Act::GoTo(column) => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.columns = vec![column.clone()];
                    e.go_to = Some(column);
                }
                if app.cmd.pq.as_ref().is_some_and(|e| e.profile) {
                    refresh_profile(app);
                }
            }
            Act::Copy(columns) => {
                if let Some(e) = app.cmd.pq.as_mut()
                    && let Some(Ok(p)) = &e.preview
                    && let Some(text) = crate::pq_columns::copied(p, &columns)
                {
                    ctx.copy_text(text);
                    e.said = Some(crate::pq_columns::copied_text(p, l));
                }
            }
            Act::Detect(columns) => detect_types(app, &columns),
            Act::ColumnQuery(column) => column_query(app, &column),
            Act::Form(f) => {
                let expand = match &f {
                    Form::Expand { column, .. } => Some(column.clone()),
                    _ => None,
                };
                let invoke = matches!(f, Form::Invoke(_));
                let combine = matches!(f, Form::Combine(_));
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.form = Some(f);
                    e.editing = None;
                    e.filter = None;
                    e.problem = None;
                }
                if let Some(c) = expand {
                    read_expand(app, &c, false);
                }
                if invoke {
                    read_functions(app);
                }
                if combine {
                    crate::pq_combine::read(app);
                }
            }
            Act::ReadCombine => crate::pq_combine::read(app),
            Act::SubmitForm => {
                let combined = match app.cmd.pq.as_ref().and_then(|e| e.form.as_ref()) {
                    Some(Form::Combine(f)) => f.ready().cloned(),
                    _ => None,
                };
                if let Some(v) = combined {
                    take_combined(app, &v);
                    continue;
                }
                let r = app
                    .cmd
                    .pq
                    .as_ref()
                    .and_then(|e| e.form.as_ref().map(|f| form_step(e, f)));
                let editing = app.cmd.pq.as_ref().and_then(|e| e.editing.clone());
                match r {
                    Some(Ok(settings)) if editing.is_some() => {
                        edit(app, EDIT_STEP, json!({"step": editing, "settings": settings}));
                    }
                    Some(Ok(step)) => transform(app, step),
                    Some(Err(why)) => {
                        if let Some(e) = app.cmd.pq.as_mut() {
                            e.problem = Some(crate::tr!(
                                l,
                                "Check the value of `{why}`",
                                "Vérifiez la valeur de `{why}`",
                                why
                            ));
                        }
                    }
                    None => {}
                }
            }
            Act::CancelForm => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.form = None;
                    e.editing = None;
                }
            }
            Act::Settings(step) => step_settings(app, &step, l),
            Act::Formula => {
                let Some(e) = app.cmd.pq.as_ref() else { continue };
                let Some(step) = e.step.clone() else { continue };
                let formula = e.formula.clone();
                edit(app, EDIT_STEP, json!({"step": step, "formula": formula}));
            }
            Act::Rename(new_name) => rename_step(app, &new_name),
            Act::Remove(step) => edit(app, REMOVE_STEP, json!({"step": step})),
            Act::RemoveUntilEnd(step) => {
                edit(app, REMOVE_STEP, json!({"step": step, "until_end": true}));
            }
            Act::Move(step, to) => edit(app, MOVE_STEP, json!({"step": step, "to": to})),
            Act::Extract(step) => extract_previous(app, &step),
            Act::Convert(to_parameter) => {
                let to = if to_parameter { "parameter" } else { "query" };
                edit(app, CONVERT, json!({"to": to}));
            }
            Act::CreateFunction => create_function(app),
            Act::InsertAfter => transform(app, json!({"kind": "custom"})),
            Act::CloseApply => close_and_apply(app),
            Act::Discard => app.cmd.pq = None,
            Act::AskClose => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    if e.has_changes() {
                        e.confirm = Some(Confirm::Close);
                    } else {
                        app.cmd.pq = None;
                    }
                }
            }
            Act::Advanced => {
                if let Some(e) = app.cmd.pq.as_mut()
                    && let Some(q) = e.selected.and_then(|i| e.queries.get(i))
                {
                    e.advanced = Some(q.draft.clone());
                    e.form = None;
                    e.filter = None;
                    e.problem = None;
                }
            }
            Act::AdvancedDone => advanced_done(app),
            Act::Format(advanced) => format_text(app, advanced),
            Act::Filter(c) => open_filter(app, &c),
            Act::FilterOk => {
                let step = app
                    .cmd
                    .pq
                    .as_ref()
                    .and_then(|e| e.filter.as_ref())
                    .and_then(filter_step);
                let editing = app.cmd.pq.as_ref().and_then(|e| e.editing.clone());
                match (step, editing) {
                    // the gear: the value-list filter written anew over its step
                    (Some(settings), Some(at)) => {
                        edit(app, EDIT_STEP, json!({"step": at, "settings": settings}));
                    }
                    (Some(step), None) => transform(app, step),
                    (None, _) => {
                        if let Some(e) = app.cmd.pq.as_mut() {
                            e.filter = None;
                            e.editing = None;
                        }
                    }
                }
            }
            Act::NewQuery(kind) => new_query_of(app, kind),
            Act::StartRename => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.renaming = e.selected.and_then(|i| e.queries.get(i)).map(|q| q.name.clone());
                }
            }
            Act::StartStepRename => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.rename = e.step.clone();
                }
            }
            Act::RenameQuery(n) => rename_query(app, &n),
            Act::AskDelete(i) => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.confirm = Some(Confirm::Delete(i));
                }
            }
            Act::Delete(i) => delete_query(app, i),
            Act::Native(step) => view_native(app, &step),
            Act::Diagnose(step) => diagnose(app, &step),
            Act::FindFormula => find_formula(app),
            Act::Recording(id) => diagnostics(app, id),
            Act::CloseRecording => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.recording.shown = false;
                }
            }
            Act::CloseDiagnosis => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.diagnosis = None;
                }
            }
            Act::CloseNative => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.native = None;
                }
            }
            Act::Tab(tab) => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.tab = tab;
                }
                // whether diagnostics run (started before this window, or by an agent)
                if tab == EditorTab::Tools {
                    diagnostics(app, pq_forms::DIAGNOSTICS);
                }
            }
            Act::Toggle(which) => toggle(app, which),
            Act::Dependencies => open_dependencies(app),
            Act::Export => export = true,
            Act::GroupField(what) => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    let text = match &what {
                        GroupEdit::Rename(f) => f.clone(),
                        _ => String::new(),
                    };
                    e.group_edit = Some((what, text));
                    e.renaming = None;
                }
            }
            Act::GroupDone => group_done(app),
            Act::GroupCancel => {
                if let Some(e) = app.cmd.pq.as_mut() {
                    e.group_edit = None;
                }
            }
            Act::RemoveGroup(folder) => remove_group(app, &folder),
            Act::MoveTo(qi, group) => move_to_group(app, qi, group),
            Act::SetLoad(qi, load) => set_load(app, qi, load),
            Act::SetInclude(qi, include) => set_include(app, qi, include),
            Act::ExpandMore(c) => read_expand(app, &c, true),
            Act::OrderGroup(folder, at) => order_group(app, &folder, at),
            Act::MoveQuery(qi, up) => move_query(app, qi, up),
            Act::Props(qi) => open_props(app, qi),
            Act::PropsOk => props_ok(app),
            Act::StepProps(step) => open_step_props(app, &step),
            Act::StepPropsOk => step_props_ok(app),
            Act::Paste(text) => paste_query(app, &text),
            Act::PasteMenu => paste_from_menu(app),
            Act::Reprofile => {
                if app.cmd.pq.as_ref().is_some_and(|e| e.profile) {
                    refresh_profile(app);
                }
            }
            Act::RefreshPreview => refresh_preview(app),
            Act::AllowFiles => crate::file_access::ask_for_query(app),
            Act::AllowLarge(error) => crate::large_results::ask_for_query(app, &error),
        }
    }
    export_results(app, export);
    poll_paste(app);
    crate::pq_live::tick(app, ctx);
    if app.cmd.pq.as_ref().is_some_and(|e| e.paste_read.is_some()) {
        // the browser's clipboard answers later
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
    }
}

/// What the window says or asks between its formula bar and its panes: the question, the query's
/// properties, the step's form, the filter menu, the messages, the native query, the diagnostics.
fn cards_ui(
    ui: &mut Ui,
    e: &mut Editor,
    export: &Option<Option<Result<Value, String>>>,
    l: Lang,
    t: &Tokens,
    acts: &mut Vec<Act>,
) {
    if let Some(c) = e.confirm.clone() {
        confirm_ui(ui, e, &c, l, t, acts);
    }
    if e.props.is_some() {
        let part = l.t("Query properties", "Propriétés de la requête");
        widgets::part(ui, part, |ui| props_ui(ui, e, l, t, acts));
    }
    if let Some(f) = e.form.clone() {
        let mut f = f;
        widgets::part(ui, l.t("Transform", "Transformer"), |ui| {
            form_ui(ui, e, &mut f, l, t, acts);
        });
        e.form = Some(f);
    }
    if e.filter.is_some() {
        let part = l.t("Filter", "Filtre");
        widgets::part(ui, part, |ui| filter_ui(ui, e, l, t, acts));
    }
    if let Some(p) = &e.problem {
        ui.label(RichText::new(format!("⚠ {p}")).color(t.warn));
    }
    if let Some(said) = &e.said {
        let r = ui.label(RichText::new(said).color(t.text_dim));
        crate::keyboard::live_region(ui.ctx(), r.id, said);
    }
    match export {
        Some(None) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(l.t("Exporting…", "Export en cours…"));
            });
        }
        Some(Some(Ok(v))) => {
            let rows = v.get("rows").and_then(Value::as_u64).unwrap_or(0);
            let path = v.get("path").and_then(Value::as_str).unwrap_or("");
            ui.label(
                RichText::new(crate::tr!(
                    l,
                    "✓ Written: {path} ({rows} rows)",
                    "✓ Écrit : {path} ({rows} lignes)",
                    path = clip(path, 200),
                    rows
                ))
                .color(t.ok),
            );
            crate::export_dialog::show_warnings(ui, l, v, t.warn);
        }
        Some(Some(Err(err))) => {
            ui.label(RichText::new(format!("✕ {}", clip(err, 400))).color(t.err));
        }
        None => {}
    }
    if let Some(n) = e.native.clone() {
        native_ui(ui, &n, l, t, acts);
    }
    if let Some(d) = e.diagnosis.clone() {
        diagnosis_ui(ui, &d, l, t, acts);
    }
    if e.recording.shown && pq_forms::recording_ui(ui, &e.recording, l, t) {
        acts.push(Act::CloseRecording);
    }
}

/// A question of the window (delete a query, close with changes).
fn confirm_ui(ui: &mut Ui, e: &mut Editor, c: &Confirm, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    egui::Frame::new()
        .fill(t.card)
        .stroke(egui::Stroke::new(1.0, t.warn))
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| match c {
                Confirm::Delete(i) => {
                    let name = e.queries.get(*i).map(|q| q.name.clone()).unwrap_or_default();
                    ui.label(
                        RichText::new(crate::tr!(l, "⚠ Delete query « {name} » ? Close & Apply deletes it from the model; queries that read it stop working.", "⚠ Supprimer la requête « {name} » ? Fermer et appliquer la supprime du modèle ; les requêtes qui la lisent ne fonctionnent plus.", name = clip(&name, 60)))
                        .color(t.text),
                    );
                    if ui.button(l.t("Delete", "Supprimer")).clicked() {
                        acts.push(Act::Delete(*i));
                    }
                    if ui.button(l.t("Keep it", "La garder")).clicked() {
                        e.confirm = None;
                    }
                }
                Confirm::Close => {
                    ui.label(
                        RichText::new(format!(
                            "⚠ {}",
                            l.t(
                                "The queries have changes that are not applied. Apply them to the model?",
                                "Les requêtes ont des modifications non appliquées. Les appliquer au modèle ?"
                            )
                        ))
                        .color(t.text),
                    );
                    if widgets::primary(ui, l.t("Apply changes", "Appliquer les modifications"), !e.busy, busy_text(l))
                        .clicked()
                        && !e.busy
                    {
                        e.confirm = None;
                        acts.push(Act::CloseApply);
                    }
                    if ui.button(l.t("Discard", "Abandonner")).clicked() {
                        acts.push(Act::Discard);
                    }
                    if ui.button(l.t("Keep editing", "Continuer l'édition")).clicked() {
                        e.confirm = None;
                    }
                }
                Confirm::ChangeType { step, merged } => {
                    let text = l.t(
                        "The step shown already gives this column a type. Replace that type, or keep it and add a second conversion after it?",
                        "L'étape affichée donne déjà un type à cette colonne. Remplacer ce type, ou le garder et ajouter une seconde conversion après lui ?",
                    );
                    let r = ui.label(RichText::new(text).color(t.text));
                    crate::keyboard::live_region(ui.ctx(), r.id, text);
                    let (ok, why) = (!e.busy, busy_text(l));
                    if widgets::primary(ui, l.t("Replace the type", "Remplacer le type"), ok, why).clicked() && ok {
                        e.confirm = None;
                        acts.push(Act::Retype(merged.clone()));
                    }
                    let add = egui::Button::new(l.t("Add a step", "Ajouter une étape"));
                    if ui.add_enabled(ok, add).why(ok, why).clicked() {
                        e.confirm = None;
                        acts.push(Act::Add(step.clone()));
                    }
                    if ui.button(l.t("Cancel", "Annuler")).clicked() {
                        e.confirm = None;
                    }
                }
                Confirm::DiscardAdvanced => {
                    ui.label(
                        RichText::new(format!(
                            "⚠ {}",
                            l.t(
                                "The query was changed in the Advanced editor. Discard these changes?",
                                "La requête a été modifiée dans l'éditeur avancé. Abandonner ces modifications ?"
                            )
                        ))
                        .color(t.text),
                    );
                    if ui
                        .button(l.t("Discard", "Abandonner"))
                        .clicked()
                    {
                        e.confirm = None;
                        e.advanced = None;
                        e.problem = None;
                    }
                    if ui.button(l.t("Keep editing", "Continuer l'édition")).clicked() {
                        e.confirm = None;
                    }
                }
            });
        });
}

/// A query's Properties: name, description, Enable load and Include in report refresh. OK holds
/// them in the window (the name through `query.rename`); Escape or Cancel closes it.
fn props_ui(ui: &mut Ui, e: &mut Editor, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let busy = e.busy;
    let Some(p) = e.props.as_mut() else { return };
    let parameter = e.queries.get(p.query).is_some_and(|q| q.parameter);
    let mut close = ui.input(|i| i.key_pressed(egui::Key::Escape));
    egui::Frame::new()
        .fill(t.card)
        .stroke(egui::Stroke::new(1.0, t.border))
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.label(
                RichText::new(l.t("Query properties", "Propriétés de la requête")).font(theme::bold(13.0)),
            );
            let r = ui.label(l.t("Name", "Nom"));
            let name = ui
                .add(
                    crate::text_box::TextEdit::singleline(&mut p.name)
                        .char_limit(256)
                        .desired_width(320.0),
                )
                .labelled_by(r.id);
            if std::mem::take(&mut p.focus) {
                // the dialog opens with the name field focused
                name.request_focus();
            }
            let r = ui.label(l.t("Description", "Description"));
            description_field(ui, &mut p.description, 320.0, r.id);
            let mut load = p.load;
            if ui
                .add_enabled(
                    !parameter,
                    egui::Checkbox::new(&mut load, l.t("Enable load", "Activer le chargement")),
                )
                .why_disabled(l.t("A parameter is not loaded", "Un paramètre n'est pas chargé"))
                .changed()
            {
                p.load = load;
            }
            let mut include = p.include && p.load;
            if ui
                .add_enabled(
                    p.load && !parameter,
                    egui::Checkbox::new(
                        &mut include,
                        l.t(
                            "Include in report refresh",
                            "Inclure dans l'actualisation du rapport",
                        ),
                    ),
                )
                .why_disabled(l.t(
                    "A query that is not loaded takes no part in a refresh",
                    "Une requête non chargée ne participe pas à l'actualisation",
                ))
                .changed()
            {
                p.include = include;
            }
            ui.label(
                RichText::new(l.t(
                    "Close & Apply writes these to the model.",
                    "Fermer et appliquer les écrit dans le modèle.",
                ))
                .color(t.text_dim),
            );
            let primary = widgets::Primary {
                label: l.t("OK", "OK"),
                enabled: !busy && !p.name.trim().is_empty(),
                why: l.t("A query needs a name.", "Une requête a besoin d'un nom."),
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
            if footer.ok() {
                acts.push(Act::PropsOk);
            }
            close |= footer.cancel.clicked();
        });
    if close {
        e.props = None;
    }
}

/// The Advanced editor: the selected query's whole M.
/// The names the M editors complete beyond the text's own: the window's queries, the preview's
/// columns and, for the formula bar, the steps before the one shown.
fn m_names(e: &Editor, formula: bool) -> m_box::Names {
    let query = e.selected.and_then(|i| e.queries.get(i));
    let steps = match (formula, query.and_then(|q| q.steps.as_ref())) {
        (true, Some(rows)) => rows
            .iter()
            .map(|r| r.name.clone())
            .take_while(|n| Some(n) != e.step.as_ref())
            .collect(),
        _ => Vec::new(),
    };
    let columns = match &e.preview {
        Some(Ok(p)) => p.columns.iter().map(|c| c.0.clone()).collect(),
        _ => Vec::new(),
    };
    m_box::Names {
        queries: e.queries.iter().map(|q| q.name.clone()).collect(),
        steps,
        columns,
    }
}

fn advanced_ui(ui: &mut Ui, e: &mut Editor, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let qname = e
        .selected
        .and_then(|i| e.queries.get(i))
        .map(|q| q.name.clone())
        .unwrap_or_default();
    let busy = e.busy;
    let names = m_names(e, false);
    let draft = e
        .selected
        .and_then(|i| e.queries.get(i))
        .map(|q| q.draft.clone())
        .unwrap_or_default();
    let assist = &mut e.m_advanced;
    let Some(text) = e.advanced.as_mut() else { return };
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(format!(
                "{} · {}",
                l.t("Advanced editor", "Éditeur avancé"),
                clip(&qname, 60)
            ))
            .font(theme::bold(14.0)),
        );
        if busy {
            ui.spinner();
        }
    });
    ui.label(
        RichText::new(l.t(
            "The whole query in M. Done checks it: a query that does not parse is not taken.",
            "Toute la requête en M. Terminé la vérifie : une requête qui ne s'analyse pas n'est pas reprise.",
        ))
        .color(t.text_dim),
    );
    let label = l.t("Query M", "M de la requête");
    let h = (ui.available_height() - 52.0).max(120.0);
    egui::ScrollArea::vertical()
        .id_salt("bicraft-pq-advanced")
        .max_height(h)
        .show(ui, |ui| {
            m_box::show(
                ui,
                text,
                assist,
                egui::Id::unique("bicraft-pq-advanced-text"),
                label,
                &names,
                18,
                f32::INFINITY,
                !busy,
                true,
                l,
            )
            .why(!busy, busy_text(l));
        });
    let can_format = !busy && !text.trim().is_empty();
    let unchanged = *text == draft;
    let done = widgets::Primary {
        label: l.t("Done", "Terminé"),
        enabled: !busy,
        why: l.t("Loading…", "Chargement…"),
    };
    let footer = widgets::dialog_footer(ui, Some(done), l.t("Cancel", "Annuler"), |ui| {
        if ui
            .add_enabled(can_format, egui::Button::new(l.t("Format", "Mettre en forme")))
            .why(can_format, if busy { busy_text(l) } else { empty_text(l) })
            .on_hover_text(l.t(
                "Lay the M out: one step per line, even spacing; comments are kept",
                "Mettre le M en forme : une étape par ligne, espacement régulier ; les commentaires restent",
            ))
            .clicked()
        {
            acts.push(Act::Format(true));
        }
    });
    if footer.ok() {
        acts.push(Act::AdvancedDone);
    }
    if footer.cancel.clicked() {
        // changes made here are lost: asked first
        if unchanged {
            e.advanced = None;
            e.problem = None;
        } else {
            e.confirm = Some(Confirm::DiscardAdvanced);
        }
    }
}

/// The comparisons a column's Text or Number filters offer (indexes into [`OPS`]).
fn filter_ops(ty: &str) -> &'static [usize] {
    match ty {
        "string" => &[0, 1, 8, 9, 6, 7],
        "int64" | "double" | "decimal" => &[0, 1, 2, 3, 4, 5],
        _ => &[0, 1],
    }
}

/// A column's filter menu: sorts, text or number filters, the value list.
fn filter_ui(ui: &mut Ui, e: &mut Editor, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let busy = e.busy;
    let Some(f) = e.filter.as_mut() else { return };
    let column = f.column.clone();
    let mut close = false;
    egui::Frame::new()
        .fill(t.card)
        .stroke(egui::Stroke::new(1.0, t.card_border))
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(crate::tr!(l, "Filter {column}", "Filtrer {column}", column = clip(&column, 60)))
                        .font(theme::bold(13.0)),
                );
                if ui
                    .add_enabled(!busy, egui::Button::new(l.t("Sort ascending", "Tri croissant")))
                    .why(!busy, busy_text(l))
                    .clicked()
                {
                    acts.push(Act::Run(
                        json!({"kind": "sort", "columns": [{"column": column, "descending": false}]}),
                    ));
                }
                if ui
                    .add_enabled(!busy, egui::Button::new(l.t("Sort descending", "Tri décroissant")))
                    .why(!busy, busy_text(l))
                    .clicked()
                {
                    acts.push(Act::Run(
                        json!({"kind": "sort", "columns": [{"column": column, "descending": true}]}),
                    ));
                }
                let numeric = matches!(f.ty.as_str(), "int64" | "double" | "decimal");
                let title = if numeric {
                    l.t("Number filters", "Filtres numériques")
                } else if f.ty == "string" {
                    l.t("Text filters", "Filtres de texte")
                } else {
                    l.t("Filters", "Filtres")
                };
                ui.menu_button(title, |ui| {
                    for &i in filter_ops(&f.ty) {
                        let Some(op) = OPS.get(i) else { continue };
                        if ui.button(format!("{}…", pick(l, *op))).clicked() {
                            acts.push(Act::Form(Form::Filter {
                                column: column.clone(),
                                op: i,
                                value: String::new(),
                            }));
                            close = true;
                            ui.close();
                        }
                    }
                });
            });
            ui.add_space(4.0);
            match &mut f.values {
                None => {
                    ui.spinner();
                }
                Some(Err(err)) => {
                    ui.label(RichText::new(format!("⚠ {}", clip(err, 600))).color(t.warn));
                }
                Some(Ok(values)) if values.is_empty() => {
                    ui.label(
                        RichText::new(l.t(
                            "The value list is offered for text, number, true/false, date and date/time columns.",
                            "La liste des valeurs est proposée pour les colonnes de texte, de nombres, vrai/faux, date et date/heure.",
                        ))
                        .color(t.text_dim),
                    );
                }
                Some(Ok(values)) => {
                    let r = ui.label(l.t("Search", "Rechercher"));
                    ui.add(
                        crate::text_box::TextEdit::singleline(&mut f.search)
                            .char_limit(256)
                            .desired_width(200.0),
                    )
                    .labelled_by(r.id);
                    let q = bicraft_env::letters::searched(&f.search);
                    let mut all = values.iter().all(|x| x.1);
                    if ui
                        .checkbox(&mut all, l.t("(Select all)", "(Sélectionner tout)"))
                        .changed()
                    {
                        for x in values.iter_mut() {
                            x.1 = all;
                        }
                    }
                    egui::ScrollArea::vertical()
                        .id_salt("bicraft-pq-filter-values")
                        .max_height(160.0)
                        .show(ui, |ui| {
                            for (v, on) in values.iter_mut() {
                                let text = if v.is_null() {
                                    "(null)".to_string()
                                } else {
                                    cell(v, l)
                                };
                                if !q.is_empty() && !bicraft_env::letters::searched(&text).contains(&q) {
                                    continue;
                                }
                                ui.checkbox(on, text);
                            }
                        });
                    if f.incomplete {
                        ui.label(
                            RichText::new(format!(
                                "⚠ {}",
                                l.t(
                                    "The list may be incomplete (the first 1000 rows).",
                                    "La liste est peut-être incomplète (les 1000 premières lignes)."
                                )
                            ))
                            .color(t.text_dim),
                        );
                    }
                }
            }
            let ticked = matches!(&f.values, Some(Ok(v)) if v.iter().any(|x| x.1));
            let primary = widgets::Primary {
                label: l.t("OK", "OK"),
                enabled: !busy && ticked,
                why: if busy {
                    l.t("Loading…", "Chargement…")
                } else {
                    l.t("Tick at least one value.", "Cochez au moins une valeur.")
                },
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
            if footer.ok() {
                acts.push(Act::FilterOk);
            }
            close |= footer.cancel.clicked();
        });
    if close {
        e.filter = None;
    }
}

/// A vertical rule of a fixed height between two columns.
fn rule(ui: &mut Ui, t: &Tokens, height: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(9.0, height.max(10.0)), egui::Sense::hover());
    ui.painter().vline(
        rect.center().x,
        rect.y_range(),
        egui::Stroke::new(1.0, t.separator),
    );
}

/// A transform button with its icon, big or small as in the main ribbon, enabled when the step it
/// needs is shown (and columns are picked); its tooltip says what it does, or why it cannot run.
fn tbutton(ui: &mut Ui, (icon, big): (Icon, bool), label: &str, tip: &str, ok: bool, why: &str) -> bool {
    let r = if big {
        widgets::big_button(ui, icon, label, ok)
    } else {
        widgets::small_button(ui, icon, label, ok, false)
    };
    let tip = if ok { tip } else { why };
    let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
    r.clicked() && ok
}

const BIG: bool = true;
const SMALL: bool = false;

/// Home › Export results.
fn export_button(ui: &mut Ui, l: Lang, ok: bool, acts: &mut Vec<Act>) {
    if tbutton(
        ui,
        (Icon::Export, SMALL),
        l.t("Export results", "Exporter les résultats"),
        l.t(
            "Write every row of the query to a CSV file",
            "Écrit toutes les lignes de la requête dans un fichier CSV",
        ),
        ok,
        l.t("Pick a query.", "Choisissez une requête."),
    ) {
        acts.push(Act::Export);
    }
}

/// The editor's ribbon, drawn like the main window's: groups of big and small icon buttons.
fn ribbon(ui: &mut Ui, e: &Editor, l: Lang, acts: &mut Vec<Act>) {
    let ready = !e.busy && e.step.is_some();
    let cols = e.columns.len();
    let first = e.columns.first().cloned().unwrap_or_default();
    let other_queries: Vec<String> = e
        .queries
        .iter()
        .enumerate()
        .filter(|(i, q)| Some(*i) != e.selected && !q.parameter)
        .map(|(_, q)| q.name.clone())
        .collect();
    let changed = e.has_changes();
    let ready = ready && e.advanced.is_none();
    // the columns of a formula not applied yet are not the step's
    let ready = ready && !e.live.shown;
    let col_ok = ready && cols > 0;
    let not = not_ready(e, l);
    let pick1 = if ready {
        l.t(
            "Click a column header first.",
            "Cliquez d'abord sur un en-tête de colonne.",
        )
    } else {
        not
    };
    let one_other = other_queries.first().cloned().unwrap_or_default();
    let no_other = l.t(
        "The model has no other query.",
        "Le modèle n'a pas d'autre requête.",
    );
    let no_other = if ready { no_other } else { not };
    let can_export = !e.busy && e.selected.is_some() && e.advanced.is_none();
    ui.horizontal(|ui| {
        // Close & Apply, Discard changes, Advanced editor
        widgets::group(ui, l, crate::registry::group_text("Query", l), |ui| {
            let apply = if changed {
                l.t("Close &\nApply", "Fermer et\nappliquer")
            } else {
                l.t("Close", "Fermer")
            };
            if tbutton(ui, (Icon::Check, BIG), apply, "", !e.busy, busy_text(l)) {
                acts.push(Act::CloseApply);
            }
            widgets::rows(ui, |ui| {
                if changed
                    && tbutton(
                        ui,
                        (Icon::Undo, SMALL),
                        l.t("Discard changes", "Abandonner"),
                        l.t(
                            "Close without applying the changes",
                            "Fermer sans appliquer les modifications",
                        ),
                        true,
                        "",
                    )
                {
                    acts.push(Act::AskClose);
                }
                if tbutton(
                    ui,
                    (Icon::Edit, SMALL),
                    l.t("Advanced editor", "Éditeur avancé"),
                    l.t(
                        "View and edit the whole query in M",
                        "Afficher et modifier toute la requête en M",
                    ),
                    !e.busy && e.selected.is_some() && e.advanced.is_none(),
                    l.t("Pick a query.", "Choisissez une requête."),
                ) {
                    acts.push(Act::Advanced);
                }
                if tbutton(
                    ui,
                    (Icon::Reload, SMALL),
                    l.t("Refresh preview", "Actualiser l'aperçu"),
                    l.t(
                        "Read the step shown again from its sources (the previews already read are kept until then)",
                        "Relit l'étape affichée depuis ses sources (les aperçus déjà lus sont gardés jusque-là)",
                    ),
                    ready,
                    l.t("Pick a step.", "Choisissez une étape."),
                ) {
                    acts.push(Act::RefreshPreview);
                }
                if !changed {
                    export_button(ui, l, can_export, acts);
                }
            });
            // three rows are all the ribbon has room for: with Discard changes there are four
            if changed {
                widgets::rows(ui, |ui| export_button(ui, l, can_export, acts));
            }
        });
        // Manage columns
        widgets::group(ui, l, crate::registry::group_text("Columns", l), |ui| {
            widgets::rows(ui, |ui| {
                if tbutton(
                    ui,
                    (Icon::Delete, SMALL),
                    l.t("Remove columns", "Supprimer les colonnes"),
                    l.t("Remove the columns picked", "Supprime les colonnes choisies"),
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Run(json!({"kind": "remove_columns", "columns": e.columns})));
                }
                if tbutton(
                    ui,
                    (Icon::Column, SMALL),
                    l.t("Keep columns", "Garder les colonnes"),
                    l.t("Remove the other columns", "Supprime les autres colonnes"),
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Run(json!({"kind": "keep_columns", "columns": e.columns})));
                }
                if tbutton(
                    ui,
                    (Icon::Rename, SMALL),
                    l.t("Rename column", "Renommer la colonne"),
                    "",
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Form(Form::Rename {
                        column: first.clone(),
                        new_name: first.clone(),
                    }));
                }
            });
            widgets::rows(ui, |ui| {
                if tbutton(
                    ui,
                    (Icon::Format, SMALL),
                    l.t("Change type", "Modifier le type"),
                    "",
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Form(Form::ChangeType { ty: 0, culture: None }));
                }
            });
            if tbutton(
                ui,
                (Icon::Table, BIG),
                l.t("Use first row\nas headers", "Première ligne\nen en-têtes"),
                "",
                ready,
                not,
            ) {
                acts.push(Act::Run(json!({"kind": "promote_headers"})));
            }
        });
        // Reduce and sort rows
        widgets::group(ui, l, crate::registry::group_text("Rows", l), |ui| {
            widgets::rows(ui, |ui| {
                if tbutton(
                    ui,
                    (Icon::Filter, SMALL),
                    l.t("Filter rows", "Filtrer les lignes"),
                    "",
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Form(Form::Filter {
                        column: first.clone(),
                        op: 0,
                        value: String::new(),
                    }));
                }
                if tbutton(
                    ui,
                    (Icon::Sort, SMALL),
                    l.t("Sort ascending", "Tri croissant"),
                    "",
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Run(
                        json!({"kind": "sort", "columns": [{"column": first, "descending": false}]}),
                    ));
                }
                if tbutton(
                    ui,
                    (Icon::Sort, SMALL),
                    l.t("Sort descending", "Tri décroissant"),
                    "",
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Run(
                        json!({"kind": "sort", "columns": [{"column": first, "descending": true}]}),
                    ));
                }
            });
            widgets::rows(ui, |ui| {
                if tbutton(
                    ui,
                    (Icon::Minus, SMALL),
                    l.t("Remove duplicates", "Supprimer les doublons"),
                    l.t(
                        "Over the columns picked, else whole rows",
                        "Sur les colonnes choisies, sinon les lignes entières",
                    ),
                    ready,
                    not,
                ) {
                    acts.push(Act::Run(
                        json!({"kind": "remove_duplicates", "columns": e.columns}),
                    ));
                }
                if tbutton(
                    ui,
                    (Icon::Edit, SMALL),
                    l.t("Replace values", "Remplacer les valeurs"),
                    "",
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Form(Form::Replace {
                        find: String::new(),
                        replace: String::new(),
                    }));
                }
            });
            widgets::rows(ui, |ui| {
                let mut more = Vec::new();
                crate::pq_tabs::reduce_rows(ui, e, ready, l, &mut more);
                acts.extend(more.into_iter().map(Act::of));
            });
        });
        // Combine
        widgets::group(ui, l, crate::registry::group_text("Combine", l), |ui| {
            if tbutton(
                ui,
                (Icon::Group, BIG),
                l.t("Group by", "Regrouper par"),
                l.t(
                    "Group by the columns picked",
                    "Regroupe selon les colonnes choisies",
                ),
                ready,
                not,
            ) {
                acts.push(Act::Form(group_form(l)));
            }
            widgets::rows(ui, |ui| {
                if tbutton(
                    ui,
                    (Icon::Link, SMALL),
                    l.t("Merge queries", "Fusionner des requêtes"),
                    "",
                    col_ok && !other_queries.is_empty(),
                    if col_ok { no_other } else { pick1 },
                ) {
                    acts.push(Act::Form(Form::Merge {
                        other: one_other.clone(),
                        key: first.clone(),
                        other_key: first.clone(),
                        join: 0,
                    }));
                }
                if tbutton(
                    ui,
                    (Icon::Layers, SMALL),
                    l.t("Expand column", "Développer la colonne"),
                    l.t(
                        "A merged table column into its columns",
                        "Une colonne de table fusionnée en ses colonnes",
                    ),
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Form(Form::Expand {
                        column: first.clone(),
                        names: None,
                        prefix: true,
                        record: false,
                        incomplete: false,
                    }));
                }
                if tbutton(
                    ui,
                    (Icon::Plus, SMALL),
                    l.t("Append queries", "Ajouter des requêtes"),
                    "",
                    ready && !other_queries.is_empty(),
                    no_other,
                ) {
                    acts.push(Act::Form(Form::Append {
                        other: one_other.clone(),
                    }));
                }
            });
            // (a second column: three buttons are the group's height)
            widgets::rows(ui, |ui| {
                let files = crate::pq_combine::column(e).filter(|_| ready);
                if tbutton(
                    ui,
                    (Icon::Folder, SMALL),
                    l.t("Combine files", "Combiner les fichiers"),
                    l.t(
                        "The files of a folder read as one of them is, one after the other",
                        "Les fichiers d'un dossier lus comme l'un d'eux, les uns à la suite des autres",
                    ),
                    files.is_some(),
                    if ready { crate::pq_combine::why(l) } else { not_ready(e, l) },
                ) && let Some(c) = files
                {
                    acts.push(Act::Form(crate::pq_combine::form(c)));
                }
            });
        });
        // Transform
        widgets::group(ui, l, crate::registry::group_text("Transform", l), |ui| {
            widgets::rows(ui, |ui| {
                let split = widgets::small_button(
                    ui,
                    Icon::Ungroup,
                    l.t("Split column", "Fractionner la colonne"),
                    col_ok,
                    false,
                )
                .why(col_ok, pick1);
                if col_ok {
                    egui::Popup::menu(&split).show(|ui| {
                        if ui.button(l.t("By delimiter", "Par délimiteur")).clicked() {
                            acts.push(Act::of(crate::pq_tabs::split_delimiter(&first, l)));
                        }
                        if ui
                            .button(l.t("By number of characters", "Par nombre de caractères"))
                            .clicked()
                        {
                            acts.push(Act::of(crate::pq_tabs::split_length(&first, l)));
                        }
                        let mut more = Vec::new();
                        crate::pq_columns::split_items(ui, e, &first, l, &mut more);
                        acts.extend(more.into_iter().map(Act::of));
                    });
                }
                if tbutton(
                    ui,
                    (Icon::Move, SMALL),
                    l.t("Unpivot other columns", "Dépivoter les autres colonnes"),
                    l.t(
                        "Turn the columns not picked into attribute and value rows",
                        "Dépivote les colonnes non choisies en lignes attribut et valeur",
                    ),
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Run(
                        json!({"kind": "unpivot", "columns": e.columns, "other": true}),
                    ));
                }
                if tbutton(
                    ui,
                    (Icon::Hierarchy, SMALL),
                    l.t("Pivot column", "Pivoter la colonne"),
                    "",
                    col_ok,
                    pick1,
                ) {
                    acts.push(Act::Form(Form::Pivot {
                        values: String::new(),
                        agg: 3,
                    }));
                }
            });
            if tbutton(
                ui,
                (Icon::Calculator, BIG),
                l.t("Custom\ncolumn", "Colonne\npersonnalisée"),
                "",
                ready,
                not,
            ) {
                acts.push(Act::Form(Form::Custom {
                    name: l.t("Custom", "Personnalisée").into(),
                    formula: String::new(),
                    ty: 0,
                }));
            }
        });
    });
}

/// The editor ribbon's tab strip (Home to Tools), the main ribbon's.
fn editor_tabs(ui: &mut Ui, e: &Editor, l: Lang, acts: &mut Vec<Act>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (tab, label) in [
            (EditorTab::Home, l.t("Home", "Accueil")),
            (EditorTab::Transform, l.t("Transform", "Transformer")),
            (EditorTab::AddColumn, l.t("Add column", "Ajouter une colonne")),
            (EditorTab::View, l.t("View", "Affichage")),
            (EditorTab::Tools, l.t("Tools", "Outils")),
        ] {
            let r = widgets::tab(ui, label, e.tab == tab, false);
            if r.clicked() && e.tab != tab {
                acts.push(Act::Tab(tab));
            }
        }
    });
}

/// The View tab: the data profiling switches (Microsoft Learn, "Using the data profiling tools")
/// and the Advanced editor.
fn view_ribbon(ui: &mut Ui, e: &Editor, l: Lang, acts: &mut Vec<Act>) {
    let ready = !e.busy && e.step.is_some() && e.advanced.is_none();
    let why = l.t("Pick a query.", "Choisissez une requête.");
    let look = |ui: &mut Ui, (which, on): (Toggle, bool), label: &str, tip: &str, acts: &mut Vec<Act>| {
        let mut v = on;
        if ui.checkbox(&mut v, label).on_hover_text(tip).clicked() {
            acts.push(Act::Toggle(which));
        }
    };
    ui.horizontal(|ui| {
        // Layout
        widgets::group(ui, l, crate::registry::group_text("Layout", l), |ui| {
            widgets::rows(ui, |ui| {
                look(
                    ui,
                    (Toggle::Settings, e.look.settings),
                    l.t("Query settings", "Paramètres de requête"),
                    l.t("The pane of the applied steps", "Le volet des étapes appliquées"),
                    acts,
                );
                look(
                    ui,
                    (Toggle::FormulaBar, e.look.formula_bar),
                    l.t("Formula bar", "Barre de formule"),
                    l.t("The M formula of the step shown", "La formule M de l'étape affichée"),
                    acts,
                );
            });
        });
        // Data preview
        widgets::group(ui, l, crate::registry::group_text("Data preview", l), |ui| {
            widgets::rows(ui, |ui| {
                look(
                    ui,
                    (Toggle::Monospaced, e.look.monospaced),
                    l.t("Monospaced", "Largeur fixe"),
                    l.t(
                        "The values in a font whose characters all have the same width",
                        "Les valeurs dans une police dont tous les caractères ont la même largeur",
                    ),
                    acts,
                );
                look(
                    ui,
                    (Toggle::Whitespace, e.look.whitespace),
                    l.t("Show whitespace", "Afficher les espaces"),
                    l.t(
                        "Marks for spaces at the ends of a text or side by side (·), no-break spaces (°), tabs (→) and line breaks (↵)",
                        "Des marques pour les espaces au bord d'un texte ou côte à côte (·), insécables (°), les tabulations (→) et les sauts de ligne (↵)",
                    ),
                    acts,
                );
            });
            ui.add_space(8.0);
            widgets::rows(ui, |ui| {
                for (which, on, label, tip) in [
                    (
                        Toggle::Quality,
                        e.quality,
                        l.t("Column quality", "Qualité de colonne"),
                        l.t(
                            "Valid, error and empty values under each column header",
                            "Valeurs valides, en erreur et vides sous chaque en-tête de colonne",
                        ),
                    ),
                    (
                        Toggle::Distribution,
                        e.distribution,
                        l.t("Column distribution", "Distribution de colonne"),
                        l.t(
                            "Distinct and unique values, with a small histogram",
                            "Valeurs distinctes et uniques, avec un petit histogramme",
                        ),
                    ),
                    (
                        Toggle::Profile,
                        e.profile,
                        l.t("Column profile", "Profil de colonne"),
                        l.t(
                            "Statistics and value distribution of the column picked, in a bottom pane",
                            "Statistiques et distribution des valeurs de la colonne choisie, dans un volet en bas",
                        ),
                    ),
                ] {
                    let mut v = on;
                    let r = ui.add_enabled(ready, egui::Checkbox::new(&mut v, label));
                    let r = r.on_hover_text(tip).why_disabled(why);
                    if r.clicked() && ready {
                        acts.push(Act::Toggle(which));
                    }
                }
            });
            widgets::rows(ui, |ui| {
                let label = l.t(
                    "Profile the entire data set",
                    "Profiler l'ensemble du jeu de données",
                );
                let mut v = e.full;
                let r = ui
                    .add_enabled(ready, egui::Checkbox::new(&mut v, label))
                    .why_disabled(why)
                    .on_hover_text(if ready {
                        l.t(
                            "Off: the top 1000 rows are profiled",
                            "Désactivé : les 1000 premières lignes sont profilées",
                        )
                    } else {
                        why
                    });
                if r.clicked() && ready {
                    acts.push(Act::Toggle(Toggle::Full));
                }
            });
        });
        // Step changes (G121, BIcraft's own)
        widgets::group(ui, l, crate::registry::group_text("Step changes", l), |ui| {
            widgets::rows(ui, |ui| {
                let mut v = e.step_diff;
                let r = ui
                    .add_enabled(
                        ready,
                        egui::Checkbox::new(&mut v, l.t("Step changes", "Modifications de l'étape")),
                    )
                    .why_disabled(why)
                    .on_hover_text(l.t(
                        "The step shown against the step before it: rows removed and added, columns changed, values changed in place",
                        "L'étape affichée comparée à l'étape précédente : lignes supprimées et ajoutées, colonnes modifiées, valeurs modifiées sur place",
                    ));
                if r.clicked() && ready {
                    acts.push(Act::Toggle(Toggle::StepDiff));
                }
                let columns: &[(String, String)] = match &e.preview {
                    Some(Ok(p)) => &p.columns,
                    _ => &[],
                };
                let ok = ready && !columns.is_empty();
                let r = widgets::small_button(
                    ui,
                    Icon::Search,
                    l.t("Go to column", "Accéder à la colonne"),
                    ok,
                    false,
                )
                .why(ok, why)
                .on_hover_text(l.t(
                    "Pick a column and show it in the preview",
                    "Choisir une colonne et l'afficher dans l'aperçu",
                ));
                if ok {
                    egui::Popup::menu(&r).show(|ui| {
                        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                            for (n, _) in columns {
                                if ui.button(clip(n, MAX_CELL)).clicked() {
                                    acts.push(Act::GoTo(n.clone()));
                                }
                            }
                        });
                    });
                }
            });
        });
        // Dependencies
        widgets::group(ui, l, crate::registry::group_text("Dependencies", l), |ui| {
            if tbutton(
                ui,
                (Icon::Model, BIG),
                l.t("Query\ndependencies", "Dépendances\nde requête"),
                l.t(
                    "A diagram of the queries, their sources and the model tables they load into",
                    "Un diagramme des requêtes, de leurs sources et des tables du modèle qu'elles chargent",
                ),
                !e.busy && e.deps.is_none() && e.advanced.is_none(),
                if e.busy {
                    busy_text(l)
                } else {
                    l.t("Close what is open first.", "Fermez d'abord ce qui est ouvert.")
                },
            ) {
                acts.push(Act::Dependencies);
            }
        });
        // Advanced
        widgets::group(ui, l, crate::registry::group_text("Advanced", l), |ui| {
            if tbutton(
                ui,
                (Icon::Edit, BIG),
                l.t("Advanced\neditor", "Éditeur\navancé"),
                l.t(
                    "View and edit the whole query in M",
                    "Afficher et modifier toute la requête en M",
                ),
                !e.busy && e.selected.is_some() && e.advanced.is_none(),
                why,
            ) {
                acts.push(Act::Advanced);
            }
        });
    });
}

/// The Tools tab: the selected step's diagnostics and native query (`query.diagnose`,
/// `query.native`), as the step's menu runs them.
fn tools_ribbon(ui: &mut Ui, e: &Editor, l: Lang, acts: &mut Vec<Act>) {
    let step = e.step.clone().filter(|_| !e.busy && e.advanced.is_none());
    let pick = l.t("Pick a step.", "Choisissez une étape.");
    // the step's folding indicator says whether a native query is sent
    let fold = step.as_ref().and_then(|s| {
        let q = e.selected.and_then(|i| e.queries.get(i))?;
        match &q.folding {
            Some(Ok(f)) => f.iter().find(|x| &x.name == s).cloned(),
            _ => None,
        }
    });
    let native = step.is_some() && fold.as_ref().is_some_and(|f| f.native);
    ui.horizontal(|ui| {
        widgets::group(ui, l, crate::registry::group_text("Step", l), |ui| {
            if tbutton(
                ui,
                (Icon::Play, BIG),
                l.t("Diagnose\nstep", "Diagnostiquer\nl'étape"),
                l.t(
                    "Evaluate the query at the selected step as a refresh does: time, rows and the requests sent to its sources",
                    "Évalue la requête à l'étape choisie comme une actualisation : durée, lignes et requêtes envoyées à ses sources",
                ),
                step.is_some(),
                pick,
            ) && let Some(s) = &step
            {
                acts.push(Act::Diagnose(s.clone()));
            }
            if tbutton(
                ui,
                (Icon::Server, BIG),
                l.t("View native\nquery", "Afficher la\nrequête native"),
                l.t(
                    "The query the source is sent for the selected step",
                    "La requête envoyée à la source pour l'étape choisie",
                ),
                native,
                if step.is_none() {
                    pick
                } else {
                    l.t(
                        "This step sends no native query to its source.",
                        "Cette étape n'envoie pas de requête native à sa source.",
                    )
                },
            ) && let Some(s) = &step
            {
                acts.push(Act::Native(s.clone()));
            }
        });
        widgets::group(ui, l, crate::registry::group_text("Session", l), |ui| {
            let running = e.recording.running;
            if tbutton(
                ui,
                (Icon::Play, BIG),
                l.t("Start\ndiagnostics", "Démarrer les\ndiagnostics"),
                l.t(
                    "Record every evaluation of the queries from now on: BIcraft's own time, rows and the requests sent to the sources",
                    "Enregistre chaque évaluation des requêtes à partir de maintenant : temps de BIcraft, lignes et requêtes envoyées aux sources",
                ),
                !running,
                l.t("Diagnostics are being recorded.", "Des diagnostics sont en cours d'enregistrement."),
            ) {
                acts.push(Act::Recording(pq_forms::DIAGNOSTICS_START));
            }
            if tbutton(
                ui,
                (Icon::Close, BIG),
                l.t("Stop\ndiagnostics", "Arrêter les\ndiagnostics"),
                l.t(
                    "Stop recording and show what was recorded",
                    "Arrête l'enregistrement et montre ce qui a été enregistré",
                ),
                running,
                l.t("Start diagnostics first.", "Démarrez d'abord les diagnostics."),
            ) {
                acts.push(Act::Recording(pq_forms::DIAGNOSTICS_STOP));
            }
        });
    });
}

/// Lines the formula bar shows: folded, and at most once expanded. A longer formula scrolls.
const BAR_ROWS: usize = 2;
const BAR_ROWS_OPEN: usize = 6;
/// A window narrower than this does not hold the queries, the preview and the steps.
const PANES_NARROW: f32 = 700.0;
/// The panes' least height, kept under the bar and the cards.
const PANES_MIN: f32 = 120.0;

fn formula_bar(ui: &mut Ui, e: &mut Editor, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let has = e.step.is_some();
    let names = m_names(e, true);
    ui.horizontal_top(|ui| {
        // the field keeps its own name (egui 0.37's `labelled_by` would name it "fx" instead)
        ui.label(RichText::new("fx").font(theme::bold(13.0)));
        let label = l.t("Formula of the step", "Formule de l'étape");
        let w = (ui.available_width() - 330.0).max(120.0);
        let enabled = has && !e.busy;
        let id = egui::Id::unique("bicraft-pq-formula-text");
        let rows = if e.formula_open { BAR_ROWS_OPEN } else { BAR_ROWS };
        let h = ui.fonts_mut(|f| f.row_height(&crate::formula::mono())) * rows as f32;
        let focused = ui.memory(|m| m.has_focus(id));
        egui::Frame::NONE
            .fill(t.field_bg)
            .stroke(egui::Stroke::new(1.0, if focused { t.ring } else { t.border }))
            .corner_radius(4)
            .inner_margin(egui::Margin::symmetric(4, 2))
            .show(ui, |ui| {
                ui.set_width(w);
                egui::ScrollArea::vertical()
                    // another step's formula starts at its first line
                    .id_salt(("bicraft-pq-formula", e.selected, &e.step))
                    .max_height(h)
                    .min_scrolled_height(h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        m_box::show(
                            ui,
                            &mut e.formula,
                            &mut e.m_formula,
                            id,
                            label,
                            &names,
                            BAR_ROWS,
                            f32::INFINITY,
                            enabled,
                            false,
                            l,
                        )
                        .why(enabled, not_ready(e, l));
                    });
            });
        let (icon, tip) = if e.formula_open {
            (
                Icon::ChevronUp,
                l.t("Collapse the formula bar", "Réduire la barre de formule"),
            )
        } else {
            (
                Icon::ChevronDown,
                l.t("Expand the formula bar", "Développer la barre de formule"),
            )
        };
        if widgets::icon_toggle(ui, icon, tip, true, false).clicked() {
            e.formula_open = !e.formula_open;
        }
        let current = e
            .selected
            .and_then(|i| e.queries.get(i))
            .and_then(|q| q.steps.as_ref())
            .and_then(|rows| rows.iter().find(|x| Some(&x.name) == e.step.as_ref()))
            .map(|x| x.expression.as_str());
        let ok = has && !e.busy && current != Some(e.formula.as_str());
        if ui
            .add_enabled(
                ok,
                egui::Button::new(l.t("Apply formula", "Appliquer la formule")),
            )
            .why(
                ok,
                if has && !e.busy {
                    l.t("The formula has not changed.", "La formule n'a pas changé.")
                } else {
                    not_ready(e, l)
                },
            )
            .clicked()
        {
            acts.push(Act::Formula);
        }
        let can_format = has && !e.busy && !e.formula.trim().is_empty();
        if ui
            .add_enabled(can_format, egui::Button::new(l.t("Format", "Mettre en forme")))
            .why(
                can_format,
                if has && !e.busy {
                    empty_text(l)
                } else {
                    not_ready(e, l)
                },
            )
            .clicked()
        {
            acts.push(Act::Format(false));
        }
        if e.busy {
            ui.spinner();
        }
    });
}

pub(crate) fn combo(ui: &mut Ui, id: &str, label: &str, items: &[&str], at: &mut usize) {
    let r = ui.label(label);
    let shown = items.get(*at).copied().unwrap_or_default();
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .width(220.0)
        .show_ui(ui, |ui| {
            for (i, it) in items.iter().enumerate() {
                ui.selectable_value(at, i, *it);
            }
        })
        .response
        .labelled_by(r.id);
}

pub(crate) fn names_combo(ui: &mut Ui, id: &str, label: &str, names: &[String], at: &mut String) {
    let r = ui.label(label);
    egui::ComboBox::from_id_salt(id)
        .selected_text(clip(at, 40))
        .width(200.0)
        .show_ui(ui, |ui| {
            for n in names {
                ui.selectable_value(at, n.clone(), clip(n, 60));
            }
        })
        .response
        .labelled_by(r.id);
}

pub(crate) fn field(ui: &mut Ui, label: &str, value: &mut String, width: f32) {
    let r = ui.label(label);
    ui.add(
        crate::text_box::TextEdit::singleline(value)
            .char_limit(4096)
            .desired_width(width),
    )
    .labelled_by(r.id);
}

/// A box for a value, or the list of the columns once its button asks for a column in its place.
fn operand(ui: &mut Ui, id: &str, label: &str, columns: &[String], v: &mut Operand, l: Lang) {
    if v.column {
        names_combo(ui, id, label, columns, &mut v.text);
    } else {
        field(ui, label, &mut v.text, 90.0);
    }
    let (words, name) = match v.column {
        true => (
            l.t("a value", "une valeur"),
            crate::tr!(l, "{label}: a value", "{label} : une valeur", label),
        ),
        false => (
            l.t("a column", "une colonne"),
            crate::tr!(l, "{label}: a column", "{label} : une colonne", label),
        ),
    };
    let r = ui.small_button(words).on_hover_text(match v.column {
        true => l.t(
            "Type a value in place of the column",
            "Saisir une valeur à la place de la colonne",
        ),
        false => l.t(
            "Take the row's value of a column in place of a value typed",
            "Prendre la valeur d'une colonne de la ligne à la place d'une valeur saisie",
        ),
    });
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    if r.clicked() {
        v.column = !v.column;
        v.text = match v.column {
            true => columns.first().cloned().unwrap_or_default(),
            false => String::new(),
        };
    }
}

/// Expand's list of the nested columns read from the data, each with its check box, "(Select all
/// columns)" first; "Load more" reads further values when the list may be incomplete.
/// Choose columns' list: the columns of the step it reads, each with its check box.
fn choose_list(ui: &mut Ui, names: &mut Option<Result<Vec<(String, bool)>, String>>, l: Lang, t: &Tokens) {
    ui.vertical(|ui| match names {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(l.t("Reading the columns…", "Lecture des colonnes…"));
            });
        }
        Some(Err(err)) => {
            ui.label(RichText::new(format!("✕ {}", clip(err, 400))).color(t.err));
        }
        Some(Ok(list)) => {
            let mut all = list.iter().all(|x| x.1);
            if ui
                .checkbox(
                    &mut all,
                    l.t("(Select all columns)", "(Sélectionner toutes les colonnes)"),
                )
                .changed()
            {
                for x in list.iter_mut() {
                    x.1 = all;
                }
            }
            egui::ScrollArea::vertical()
                .id_salt("bicraft-pq-choose")
                .max_height(160.0)
                .show(ui, |ui| {
                    for (name, on) in list.iter_mut() {
                        ui.checkbox(on, clip(name, 60));
                    }
                });
        }
    });
}

fn expand_list(
    ui: &mut Ui,
    column: &str,
    names: &mut Option<Result<Vec<(String, bool)>, String>>,
    incomplete: bool,
    l: Lang,
    t: &Tokens,
    acts: &mut Vec<Act>,
) {
    ui.vertical(|ui| match names {
        None => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(l.t("Reading the nested columns…", "Lecture des colonnes imbriquées…"));
            });
        }
        Some(Err(err)) => {
            ui.label(RichText::new(format!("✕ {}", clip(err, 400))).color(t.err));
        }
        Some(Ok(list)) if list.is_empty() => {
            ui.label(
                RichText::new(format!(
                    "⚠ {}",
                    l.t(
                        "The column holds no nested tables or records to expand.",
                        "La colonne ne contient aucune table ni aucun enregistrement imbriqué à développer.",
                    )
                ))
                .color(t.warn),
            );
        }
        Some(Ok(list)) => {
            let mut all = list.iter().all(|x| x.1);
            if ui
                .checkbox(
                    &mut all,
                    l.t("(Select all columns)", "(Sélectionner toutes les colonnes)"),
                )
                .changed()
            {
                for x in list.iter_mut() {
                    x.1 = all;
                }
            }
            egui::ScrollArea::vertical()
                .id_salt("bicraft-pq-expand")
                .max_height(160.0)
                .show(ui, |ui| {
                    for (name, on) in list.iter_mut() {
                        ui.checkbox(on, clip(name, 60));
                    }
                });
            if incomplete {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "⚠ {}",
                            l.t(
                                "The list may be incomplete.",
                                "La liste est peut-être incomplète.",
                            )
                        ))
                        .color(t.text_dim),
                    );
                    if ui
                        .button(l.t("Load more", "Charger plus"))
                        .on_hover_text(l.t(
                            "Read the names in more of the column's values",
                            "Lire les noms dans davantage de valeurs de la colonne",
                        ))
                        .clicked()
                    {
                        acts.push(Act::ExpandMore(column.to_string()));
                    }
                });
            }
        }
    });
}

fn form_ui(ui: &mut Ui, e: &Editor, f: &mut Form, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let columns: Vec<String> = match &e.preview {
        Some(Ok(p)) => p.columns.iter().map(|(n, _)| n.clone()).collect(),
        _ => Vec::new(),
    };
    let others: Vec<String> = e
        .queries
        .iter()
        .enumerate()
        .filter(|(i, q)| Some(*i) != e.selected && !q.parameter)
        .map(|(_, q)| q.name.clone())
        .collect();
    let picked = clip(&e.columns.join(", "), 80);
    egui::Frame::new()
        .fill(t.card)
        .stroke(egui::Stroke::new(1.0, t.card_border))
        .inner_margin(8.0)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                match f {
                    Form::Filter { column, op, value } => {
                        ui.label(
                            RichText::new(l.t("Filter rows", "Filtrer les lignes")).font(theme::bold(13.0)),
                        );
                        names_combo(ui, "pq-filter-col", l.t("Column", "Colonne"), &columns, column);
                        let ops: Vec<&str> = OPS.iter().map(|o| pick(l, *o)).collect();
                        combo(
                            ui,
                            "pq-filter-op",
                            l.t("Keep rows where", "Garder les lignes où"),
                            &ops,
                            op,
                        );
                        if OPS.get(*op).is_some_and(|o| !o.0.starts_with("is_")) {
                            field(ui, l.t("Value", "Valeur"), value, 160.0);
                        }
                    }
                    Form::Rename { column, new_name } => {
                        ui.label(
                            RichText::new(l.t("Rename column", "Renommer la colonne"))
                                .font(theme::bold(13.0)),
                        );
                        ui.label(clip(column, 60));
                        field(ui, l.t("New name", "Nouveau nom"), new_name, 200.0);
                    }
                    Form::ChangeType { ty, culture } => {
                        ui.label(
                            RichText::new(l.t("Change type", "Modifier le type")).font(theme::bold(13.0)),
                        );
                        ui.label(picked.clone());
                        let types: Vec<&str> = TYPES.iter().map(|x| pick(l, *x)).collect();
                        combo(ui, "pq-type", l.t("Type", "Type##data type"), &types, ty);
                        let model = l.t("The model's", "Celle du modèle").to_string();
                        let known = bicraft_locale::Locale::all().iter().map(|c| c.name.to_string());
                        let all: Vec<String> = std::iter::once(model.clone()).chain(known).collect();
                        let mut at = culture.take().unwrap_or_else(|| model.clone());
                        names_combo(ui, "pq-culture", l.t("Culture", "Culture"), &all, &mut at);
                        *culture = (at != model).then_some(at);
                    }
                    Form::Replace { find, replace } => {
                        ui.label(
                            RichText::new(l.t("Replace values", "Remplacer les valeurs"))
                                .font(theme::bold(13.0)),
                        );
                        ui.label(picked.clone());
                        field(ui, l.t("Value to find", "Valeur à rechercher"), find, 140.0);
                        field(ui, l.t("Replace with", "Remplacer par"), replace, 140.0);
                    }
                    Form::Group { aggs } => {
                        ui.label(RichText::new(l.t("Group by", "Regrouper par")).font(theme::bold(13.0)));
                        ui.label(if picked.is_empty() {
                            l.t("(all rows)", "(toutes les lignes)").to_string()
                        } else {
                            picked.clone()
                        });
                        let names: Vec<&str> = AGGS.iter().map(|x| pick(l, *x)).collect();
                        let n = aggs.len();
                        let mut drop = None;
                        for (i, a) in aggs.iter_mut().enumerate() {
                            if i > 0 {
                                ui.end_row();
                            }
                            let at = i.saturating_add(1);
                            let [new, op, column] = if n > 1 {
                                [
                                    crate::tr!(l, "New column {at}", "Nouvelle colonne {at}", at),
                                    crate::tr!(l, "Operation {at}", "Opération {at}", at),
                                    crate::tr!(l, "Column {at}", "Colonne {at}", at),
                                ]
                            } else {
                                [
                                    l.t("New column", "Nouvelle colonne").to_string(),
                                    l.t("Operation", "Opération").to_string(),
                                    l.t("Column", "Colonne").to_string(),
                                ]
                            };
                            field(ui, &new, &mut a.name, 120.0);
                            combo(ui, &format!("pq-group-op-{i}"), &op, &names, &mut a.op);
                            if reads_column(a.op) {
                                names_combo(
                                    ui,
                                    &format!("pq-group-col-{i}"),
                                    &column,
                                    &columns,
                                    &mut a.column,
                                );
                            }
                            let remove =
                                crate::tr!(l, "Remove aggregation {at}", "Supprimer l'agrégation {at}", at);
                            if n > 1 && ui.button(remove).clicked() {
                                drop = Some(i);
                            }
                        }
                        if let Some(i) = drop
                            && i < aggs.len()
                        {
                            aggs.remove(i);
                        }
                        ui.end_row();
                        if aggs.len() < 100
                            && ui
                                .button(l.t("Add aggregation", "Ajouter une agrégation"))
                                .clicked()
                        {
                            aggs.push(GroupAgg {
                                name: String::new(),
                                op: 2,
                                column: String::new(),
                            });
                        }
                    }
                    Form::Merge {
                        other,
                        key,
                        other_key,
                        join,
                    } => {
                        ui.label(
                            RichText::new(l.t("Merge queries", "Fusionner des requêtes"))
                                .font(theme::bold(13.0)),
                        );
                        names_combo(ui, "pq-merge-key", l.t("Column", "Colonne"), &columns, key);
                        names_combo(
                            ui,
                            "pq-merge-other",
                            l.t("With query", "Avec la requête"),
                            &others,
                            other,
                        );
                        field(ui, l.t("Its column", "Sa colonne"), other_key, 120.0);
                        let joins: Vec<&str> = JOINS.iter().map(|x| pick(l, *x)).collect();
                        combo(
                            ui,
                            "pq-merge-join",
                            l.t("Join kind", "Type de jointure"),
                            &joins,
                            join,
                        );
                    }
                    Form::Append { other } => {
                        ui.label(
                            RichText::new(l.t("Append queries", "Ajouter des requêtes"))
                                .font(theme::bold(13.0)),
                        );
                        names_combo(
                            ui,
                            "pq-append-other",
                            l.t("Query to append", "Requête à ajouter"),
                            &others,
                            other,
                        );
                    }
                    Form::Expand {
                        column,
                        names,
                        prefix,
                        incomplete,
                        ..
                    } => {
                        ui.label(
                            RichText::new(l.t("Expand column", "Développer la colonne"))
                                .font(theme::bold(13.0)),
                        );
                        ui.label(clip(column, 60));
                        expand_list(ui, column, names, *incomplete, l, t, acts);
                        ui.checkbox(
                            prefix,
                            l.t(
                                "Use original column name as prefix",
                                "Utiliser le nom de colonne d'origine comme préfixe",
                            ),
                        );
                    }
                    Form::Pivot { values, agg } => {
                        ui.label(
                            RichText::new(l.t("Pivot column", "Pivoter la colonne")).font(theme::bold(13.0)),
                        );
                        ui.label(picked.clone());
                        names_combo(
                            ui,
                            "pq-pivot-values",
                            l.t("Values column", "Colonne de valeurs"),
                            &columns,
                            values,
                        );
                        let mut aggs: Vec<&str> = vec![l.t("Don't aggregate", "Ne pas agréger")];
                        aggs.extend(AGGS.iter().filter(|a| a.0 != "all_rows").map(|x| pick(l, *x)));
                        combo(ui, "pq-pivot-agg", l.t("Aggregate", "Agréger"), &aggs, agg);
                    }
                    Form::Custom { name, formula, ty } => {
                        ui.label(
                            RichText::new(l.t("Custom column", "Colonne personnalisée"))
                                .font(theme::bold(13.0)),
                        );
                        field(
                            ui,
                            l.t("New column name", "Nom de la nouvelle colonne"),
                            name,
                            140.0,
                        );
                        let r = ui.label(l.t("Formula (M, each row)", "Formule (M, pour chaque ligne)"));
                        ui.add(
                            crate::text_box::TextEdit::singleline(formula)
                                .code_editor()
                                .code(crate::bidi_code::Code::M)
                                .lock_focus(false)
                                .char_limit(1 << 16)
                                .desired_width(320.0)
                                .hint_text("[Qty] * 2"),
                        )
                        .labelled_by(r.id);
                        let mut types: Vec<&str> = vec![l.t("Not set", "Non défini")];
                        types.extend(TYPES.iter().map(|x| pick(l, *x)));
                        combo(
                            ui,
                            "pq-custom-type",
                            l.t("Data type", "Type de données"),
                            &types,
                            ty,
                        );
                    }
                    Form::Choose { names, .. } => {
                        ui.label(
                            RichText::new(l.t("Choose columns", "Choisir les colonnes"))
                                .font(theme::bold(13.0)),
                        );
                        choose_list(ui, names, l, t);
                    }
                    Form::Params { title, fields, .. } => {
                        ui.label(RichText::new(clip(title, 60)).font(theme::bold(13.0)));
                        if !picked.is_empty() {
                            ui.label(picked.clone());
                        }
                        // (rows for the parts: how many columns is not asked)
                        let rows = fields.iter().any(|x| x.key == "rows" && x.value == "true");
                        for x in fields.iter_mut().filter(|x| !(rows && x.key == "parts")) {
                            if let FieldKind::Choice(all) = x.kind {
                                let words: Vec<&str> = all.iter().map(|c| pick(l, *c)).collect();
                                let mut at = all.iter().position(|c| c.0 == x.value).unwrap_or(0);
                                combo(ui, x.key, l.t(x.en, x.fr), &words, &mut at);
                                if let Some(c) = all.get(at) {
                                    x.value = c.0.to_string();
                                }
                                continue;
                            }
                            let w = match x.kind {
                                FieldKind::Text | FieldKind::Positions => 140.0,
                                _ => 70.0,
                            };
                            field(ui, l.t(x.en, x.fr), &mut x.value, w);
                        }
                    }
                    Form::Examples(f) => {
                        if pq_forms::examples_ui(ui, e, f, l, t) {
                            acts.push(Act::FindFormula);
                        }
                    }
                    Form::Invoke(f) => pq_forms::invoke_ui(ui, e, f, l, t),
                    Form::Combine(f) => {
                        if crate::pq_combine::show(ui, f, l, t) {
                            acts.push(Act::ReadCombine);
                        }
                    }
                    Form::Conditional {
                        name,
                        rules,
                        otherwise,
                    } => {
                        ui.label(
                            RichText::new(l.t("Conditional column", "Colonne conditionnelle"))
                                .font(theme::bold(13.0)),
                        );
                        field(
                            ui,
                            l.t("New column name", "Nom de la nouvelle colonne"),
                            name,
                            120.0,
                        );
                        let ops: Vec<&str> = OPS.iter().map(|o| pick(l, *o)).collect();
                        let n = rules.len();
                        let mut drop = None;
                        for (i, r) in rules.iter_mut().enumerate() {
                            ui.end_row();
                            ui.label(if i == 0 {
                                l.t("If", "Si")
                            } else {
                                l.t("Else if", "Sinon si")
                            });
                            names_combo(
                                ui,
                                &format!("pq-cond-col-{i}"),
                                l.t("Column", "Colonne"),
                                &columns,
                                &mut r.column,
                            );
                            combo(
                                ui,
                                &format!("pq-cond-op-{i}"),
                                l.t("Operator", "Opérateur"),
                                &ops,
                                &mut r.op,
                            );
                            if OPS.get(r.op).is_some_and(|o| !o.0.starts_with("is_")) {
                                operand(
                                    ui,
                                    &format!("pq-cond-value-{i}"),
                                    l.t("Value", "Valeur"),
                                    &columns,
                                    &mut r.value,
                                    l,
                                );
                            }
                            operand(
                                ui,
                                &format!("pq-cond-output-{i}"),
                                l.t("Output", "Sortie"),
                                &columns,
                                &mut r.output,
                                l,
                            );
                            if n > 1 && ui.button(l.t("Remove clause", "Supprimer la clause")).clicked() {
                                drop = Some(i);
                            }
                        }
                        if let Some(i) = drop
                            && i < rules.len()
                        {
                            rules.remove(i);
                        }
                        ui.end_row();
                        if rules.len() < 100 && ui.button(l.t("Add clause", "Ajouter une clause")).clicked() {
                            rules.push(CondRule {
                                column: columns.first().cloned().unwrap_or_default(),
                                op: 0,
                                value: Operand::default(),
                                output: Operand::default(),
                            });
                        }
                        operand(ui, "pq-cond-else", l.t("Else", "Sinon"), &columns, otherwise, l);
                    }
                }
                // a formula is added once it is found and shown
                let missing = match f {
                    Form::Examples(f) if f.current().is_none() => {
                        Some(l.t("Find the formula first.", "Cherchez d'abord la formule."))
                    }
                    Form::Invoke(f) if !f.ready() => Some(l.t(
                        "Pick a function query first.",
                        "Choisissez d'abord une requête de fonction.",
                    )),
                    Form::Combine(f) if f.ready().is_none() => Some(l.t(
                        "Read the example file first.",
                        "Lisez d'abord le fichier d'exemple.",
                    )),
                    _ => None,
                };
                let primary = widgets::Primary {
                    label: l.t("OK", "OK"),
                    enabled: !e.busy && missing.is_none(),
                    why: missing.unwrap_or(l.t("Loading…", "Chargement…")),
                };
                let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
                if footer.ok() {
                    acts.push(Act::SubmitForm);
                }
                if footer.cancel.clicked() {
                    acts.push(Act::CancelForm);
                }
            });
        });
}

/// Why a control waits for the window's work.
pub(crate) fn busy_text(l: Lang) -> &'static str {
    l.t("The window is busy", "La fenêtre est occupée")
}

/// Why the commands on the preview's columns are greyed: the window's work, or rows of a formula
/// that is not applied yet.
fn columns_wait(e: &Editor, l: Lang) -> &'static str {
    if e.live.shown && !e.busy {
        crate::pq_live::not_applied(l)
    } else {
        busy_text(l)
    }
}

fn empty_text(l: Lang) -> &'static str {
    l.t("Nothing is written.", "Rien n'est écrit.")
}

/// Why the commands on the step shown are greyed: the window's work, or no step.
pub(crate) fn not_ready(e: &Editor, l: Lang) -> &'static str {
    if e.busy {
        busy_text(l)
    } else if e.live.shown {
        crate::pq_live::not_applied(l)
    } else {
        l.t("Select a query first.", "Sélectionnez d'abord une requête.")
    }
}

/// New query, Duplicate, Reference, Rename and Delete of the queries list (and of a query's
/// context menu).
fn query_tools(ui: &mut Ui, e: &Editor, i: Option<usize>, l: Lang, acts: &mut Vec<Act>, menu: bool) {
    let free = !e.busy;
    let picked = free && i.is_some();
    let why = if free {
        l.t("Select a query first.", "Sélectionnez d'abord une requête.")
    } else {
        busy_text(l)
    };
    let mut item = |ui: &mut Ui, icon: Icon, label: &str, ok: bool, act: Act| {
        let r = widgets::small_button(ui, icon, label, ok, false).why(ok, why);
        if r.clicked() && ok {
            if let (Some(i), false) = (i, e.selected == i) {
                acts.push(Act::Query(i));
            }
            acts.push(act);
            if menu {
                ui.close();
            }
        }
    };
    item(
        ui,
        Icon::Plus,
        l.t("New query", "Nouvelle requête"),
        free,
        Act::NewQuery("blank"),
    );
    item(
        ui,
        Icon::Duplicate,
        l.t("Duplicate", "Dupliquer"),
        picked,
        Act::NewQuery("duplicate"),
    );
    item(
        ui,
        Icon::Link,
        l.t("Reference", "Référence"),
        picked,
        Act::NewQuery("reference"),
    );
    item(
        ui,
        Icon::Rename,
        l.t("Rename query", "Renommer la requête"),
        picked,
        Act::StartRename,
    );
    item(
        ui,
        Icon::Delete,
        l.t("Delete query", "Supprimer la requête"),
        picked,
        Act::AskDelete(i.unwrap_or_default()),
    );
}

fn queries_pane(ui: &mut Ui, e: &mut Editor, l: Lang, t: &Tokens, h: f32, acts: &mut Vec<Act>) {
    ui.vertical(|ui| {
        ui.set_width(200.0);
        ui.set_height(h);
        ui.label(
            RichText::new(crate::tr!(
                l,
                "Queries [{count}]",
                "Requêtes [{count}]",
                count = e.queries.len()
            ))
            .font(theme::bold(13.0)),
        );
        ui.horizontal_wrapped(|ui| {
            query_tools(ui, e, e.selected, l, acts, false);
            if widgets::small_button(
                ui,
                Icon::Folder,
                l.t("New group", "Nouveau groupe"),
                !e.busy,
                false,
            )
            .why(!e.busy, busy_text(l))
            .clicked()
                && !e.busy
            {
                acts.push(Act::GroupField(GroupEdit::New));
            }
        });
        let busy = e.busy;
        if let Some(new_name) = e.renaming.as_mut() {
            let caption = l.t("New query name", "Nouveau nom de la requête");
            let current = e.selected.and_then(|i| e.queries.get(i)).map(|q| q.name.clone());
            let cancel = widgets::part(ui, caption, |ui| {
                let r = ui.label(caption);
                ui.add(
                    crate::text_box::TextEdit::singleline(new_name)
                        .char_limit(256)
                        .desired_width(180.0),
                )
                .labelled_by(r.id);
                let name = new_name.trim().to_string();
                let mut cancel = false;
                ui.horizontal(|ui| {
                    let ok = !busy && !name.is_empty() && current.as_deref() != Some(name.as_str());
                    if ui
                        .add_enabled(ok, egui::Button::new(l.t("Rename", "Renommer")))
                        .why(
                            ok,
                            if busy {
                                busy_text(l)
                            } else {
                                l.t("Type another name first.", "Saisissez d'abord un autre nom.")
                            },
                        )
                        .clicked()
                        && ok
                    {
                        acts.push(Act::RenameQuery(name.clone()));
                    }
                    if ui.button(l.t("Cancel", "Annuler")).clicked() {
                        cancel = true;
                    }
                });
                cancel
            });
            if cancel {
                e.renaming = None;
            }
        }
        if let Some((what, text)) = e.group_edit.as_mut() {
            group_field(ui, what, text, busy, l, acts);
        }
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("bicraft-pq-queries")
            .max_height(h - 24.0)
            .show(ui, |ui| {
                if e.queries.is_empty() && !e.busy {
                    ui.label(
                        RichText::new(l.t(
                            "The model has no Power Query (M) query.",
                            "Le modèle n'a aucune requête Power Query (M).",
                        ))
                        .color(t.text_dim),
                    );
                }
                let e: &Editor = e;
                // the model's groups in model order, each with its queries (a subgroup indented
                // by its depth), then the queries in no group
                for g in &e.groups {
                    let depth = g.matches('\\').count();
                    let members: Vec<usize> = e
                        .queries
                        .iter()
                        .enumerate()
                        .filter(|(_, q)| in_group(q, g))
                        .map(|(i, _)| i)
                        .collect();
                    group_header(ui, e, g, members.len(), l, t, acts);
                    for i in members {
                        query_row(ui, e, i, (depth as f32 + 1.0) * 12.0, l, t, acts);
                    }
                }
                let others: Vec<usize> = e
                    .queries
                    .iter()
                    .enumerate()
                    .filter(|(_, q)| !e.groups.iter().any(|g| in_group(q, g)))
                    .map(|(i, _)| i)
                    .collect();
                let indent = if e.groups.is_empty() {
                    0.0
                } else {
                    let r = ui.add(
                        egui::Label::new(
                            RichText::new(crate::tr!(
                                l,
                                "Other queries [{count}]",
                                "Autres requêtes [{count}]",
                                count = others.len()
                            ))
                            .font(theme::bold(12.0)),
                        )
                        .sense(egui::Sense::hover()),
                    );
                    // a query dropped here leaves its group
                    drop_target(ui, e, &r, None, &[], t, acts);
                    12.0
                };
                for i in others {
                    query_row(ui, e, i, indent, l, t, acts);
                }
            });
    });
}

/// Whether query `q` is in group `g` (names compare without case, as the engine's).
fn in_group(q: &Query, g: &str) -> bool {
    q.group.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(g))
}

/// The group name field: a new group's name, a group's new name, or the new group a query
/// moves to.
fn group_field(ui: &mut Ui, what: &GroupEdit, text: &mut String, busy: bool, l: Lang, acts: &mut Vec<Act>) {
    let caption = match what {
        GroupEdit::New => l.t("New group name", "Nom du nouveau groupe"),
        GroupEdit::Rename(_) => l.t("Group's new name", "Nouveau nom du groupe"),
        GroupEdit::MoveNew(_) => l.t("Move to new group", "Déplacer vers un nouveau groupe"),
    };
    // (a part of its own: its Cancel is told from the others of the window)
    widgets::part(ui, caption, |ui| {
        let r = ui.label(caption);
        let edit = ui
            .add(
                crate::text_box::TextEdit::singleline(text)
                    .char_limit(256)
                    .desired_width(180.0),
            )
            .labelled_by(r.id);
        let ok = !busy && !text.trim().is_empty();
        let enter = edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            let clicked = ui
                .add_enabled(ok, egui::Button::new(l.t("OK", "OK")))
                .why(
                    ok,
                    if busy {
                        busy_text(l)
                    } else {
                        l.t("Type a name.", "Saisissez un nom.")
                    },
                )
                .clicked();
            if (clicked || enter) && ok {
                acts.push(Act::GroupDone);
            }
            if ui.button(l.t("Cancel", "Annuler")).clicked() {
                acts.push(Act::GroupCancel);
            }
        });
    });
}

/// A query group's row: its folder icon, its last name and its count; its menu renames or
/// deletes it.
fn group_header(
    ui: &mut Ui,
    e: &Editor,
    folder: &str,
    count: usize,
    l: Lang,
    t: &Tokens,
    acts: &mut Vec<Act>,
) {
    ui.horizontal(|ui| {
        ui.add_space(folder.matches('\\').count() as f32 * 12.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
        icons::paint(ui.painter(), rect, Icon::Folder, t.text, false);
        let name = folder.rsplit('\\').next().unwrap_or(folder);
        let r = ui
            .selectable_label(
                false,
                RichText::new(format!("{} [{count}]", clip(name, 40))).font(theme::bold(12.0)),
            )
            .on_hover_text(crate::tr!(
                l,
                "Query group: {folder}",
                "Groupe de requêtes : {folder}",
                folder
            ));
        let free = !e.busy;
        // its place among its sibling groups: Move up / Move down, Alt+Shift+↑ / ↓, or a drag
        let sibs = siblings(e, folder);
        let at = sibs.iter().position(|g| g == folder).unwrap_or(0);
        let last = sibs.len().saturating_sub(1);
        let r = r.interact(egui::Sense::click_and_drag());
        r.dnd_set_drag_payload(GroupDrag(folder.to_string()));
        drop_target(ui, e, &r, Some(folder), &sibs, t, acts);
        if free && r.has_focus() {
            let (up, down) = ui.input_mut(|i| {
                (
                    i.consume_key(egui::Modifiers::ALT | egui::Modifiers::SHIFT, egui::Key::ArrowUp),
                    i.consume_key(
                        egui::Modifiers::ALT | egui::Modifiers::SHIFT,
                        egui::Key::ArrowDown,
                    ),
                )
            });
            if up && at > 0 {
                acts.push(Act::OrderGroup(folder.to_string(), at - 1));
            }
            if down && at < last {
                acts.push(Act::OrderGroup(folder.to_string(), at + 1));
            }
        }
        crate::keyboard::context_menu(&r, |ui| {
            if widgets::small_button(
                ui,
                Icon::ChevronUp,
                l.t("Move up", "Monter"),
                free && at > 0,
                false,
            )
            .why(
                free && at > 0,
                if free {
                    l.t("Already the first group.", "Déjà le premier groupe.")
                } else {
                    busy_text(l)
                },
            )
            .on_hover_text(l.t(
                "Before the group above it (Alt+Shift+↑)",
                "Avant le groupe au-dessus (Alt+Maj+↑)",
            ))
            .clicked()
                && free
                && at > 0
            {
                acts.push(Act::OrderGroup(folder.to_string(), at - 1));
                ui.close();
            }
            if widgets::small_button(
                ui,
                Icon::ChevronDown,
                l.t("Move down", "Descendre"),
                free && at < last,
                false,
            )
            .why(
                free && at < last,
                if free {
                    l.t("Already the last group.", "Déjà le dernier groupe.")
                } else {
                    busy_text(l)
                },
            )
            .on_hover_text(l.t(
                "After the group below it (Alt+Shift+↓)",
                "Après le groupe en dessous (Alt+Maj+↓)",
            ))
            .clicked()
                && free
                && at < last
            {
                acts.push(Act::OrderGroup(folder.to_string(), at + 1));
                ui.close();
            }
            if widgets::small_button(
                ui,
                Icon::Rename,
                l.t("Rename group", "Renommer le groupe"),
                free,
                false,
            )
            .why(free, busy_text(l))
            .clicked()
                && free
            {
                acts.push(Act::GroupField(GroupEdit::Rename(folder.to_string())));
                ui.close();
            }
            if widgets::small_button(
                ui,
                Icon::Delete,
                l.t("Delete group", "Supprimer le groupe"),
                free,
                false,
            )
            .why(free, busy_text(l))
            .on_hover_text(l.t(
                "Its queries move up a level; none is deleted",
                "Ses requêtes remontent d'un niveau ; aucune n'est supprimée",
            ))
            .clicked()
                && free
            {
                acts.push(Act::RemoveGroup(folder.to_string()));
                ui.close();
            }
        });
    });
}

/// A query row dragged in the queries list (its index).
#[derive(Debug, Clone, Copy)]
struct QueryDrag(usize);

/// A query group's row dragged in the queries list (its folder).
#[derive(Debug, Clone)]
struct GroupDrag(String);

/// A group's row (`folder`) or the "Other queries" row (none) as a drop target: a query dropped
/// there moves to that group (out of every group); a sibling group dropped on a group's row takes
/// its place. The target is outlined while something that can go there hovers it.
fn drop_target(
    ui: &Ui,
    e: &Editor,
    r: &egui::Response,
    folder: Option<&str>,
    sibs: &[String],
    t: &Tokens,
    acts: &mut Vec<Act>,
) {
    if e.busy {
        return;
    }
    let query_fits = |d: &QueryDrag| {
        e.queries.get(d.0).is_some_and(|q| match folder {
            Some(f) => !in_group(q, f),
            None => q.group.is_some(),
        })
    };
    let group_fits = |d: &GroupDrag| folder.is_some_and(|f| d.0 != f) && sibs.contains(&d.0);
    let hovered = r.dnd_hover_payload::<QueryDrag>().is_some_and(|d| query_fits(&d))
        || r.dnd_hover_payload::<GroupDrag>().is_some_and(|d| group_fits(&d));
    if hovered {
        ui.painter().rect_stroke(
            r.rect.expand(1.0),
            2.0,
            egui::Stroke::new(2.0, t.ring),
            egui::StrokeKind::Outside,
        );
    }
    // a release takes whatever is dragged: each kind is taken only when it is the one dragged
    if r.dnd_hover_payload::<QueryDrag>().is_some()
        && let Some(d) = r.dnd_release_payload::<QueryDrag>()
        && query_fits(&d)
    {
        acts.push(Act::MoveTo(d.0, folder.map(str::to_string)));
    }
    if r.dnd_hover_payload::<GroupDrag>().is_some()
        && let Some(d) = r.dnd_release_payload::<GroupDrag>()
        && group_fits(&d)
        && let Some(at) = folder.and_then(|f| sibs.iter().position(|g| g == f))
    {
        acts.push(Act::OrderGroup(d.0.clone(), at));
    }
}

/// One query's row of the list, indented by `indent` points.
fn query_row(ui: &mut Ui, e: &Editor, i: usize, indent: f32, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let Some(q) = e.queries.get(i) else { return };
    ui.horizontal(|ui| {
        ui.add_space(indent);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::hover());
        let icon = if q.source == "query" {
            Icon::List
        } else {
            Icon::Table
        };
        icons::paint(ui.painter(), rect, icon, t.text, false);
        let mut label = clip(&q.name, 40);
        if q.changed()
            || q.renamed()
            || q.regrouped()
            || q.load_changed()
            || q.include_changed()
            || q.description_changed()
        {
            label.push_str(" *");
        }
        let mut text = RichText::new(label);
        if q.parameter {
            text = text.color(t.text_dim);
        }
        if !q.load {
            // a query that is not loaded is in italics, and its tip says so
            text = text.italics();
        }
        let tip = match (q.source.as_str(), q.changed()) {
            ("new", _) => l.t(
                "New query: Close & Apply loads it",
                "Nouvelle requête : Fermer et appliquer la charge",
            ),
            (_, true) => l.t(
                "Changed: Close & Apply writes it",
                "Modifiée : Fermer et appliquer l'écrit",
            ),
            ("query", _) if q.parameter => l.t("Parameter", "Paramètre"),
            ("query", _) => l.t(
                "Shared query, not loaded into the model",
                "Requête partagée, non chargée dans le modèle",
            ),
            _ => l.t("Table query", "Requête de table"),
        };
        let r = ui
            .selectable_label(e.selected == Some(i), text)
            .on_hover_text(tip);
        // dragged onto a group's row (or Other queries) it moves there; Move to group is the
        // keyboard's way
        let r = r.interact(egui::Sense::click_and_drag());
        r.dnd_set_drag_payload(QueryDrag(i));
        if r.clicked() {
            // the list takes the focus: Ctrl+V pastes there
            r.request_focus();
            acts.push(Act::Query(i));
        }
        if r.has_focus()
            && !e.busy
            && let Some(text) = ui.input(|inp| {
                inp.events.iter().find_map(|ev| match ev {
                    egui::Event::Paste(t) => Some(t.clone()),
                    _ => None,
                })
            })
        {
            acts.push(Act::Paste(text));
        }
        crate::keyboard::context_menu(&r, |ui| {
            query_copy(ui, q, l);
            query_paste(ui, e, l, acts);
            query_tools(ui, e, Some(i), l, acts, true);
            query_convert(ui, e, i, l, acts);
            query_order_items(ui, e, i, l, acts);
            ui.separator();
            group_menu(ui, e, i, l, acts);
            ui.separator();
            query_advanced(ui, e, i, l, acts);
            query_props_item(ui, e, i, l, acts);
        });
    });
}

/// A query's Create function, and Convert to parameter (Convert to query on a parameter).
fn query_convert(ui: &mut Ui, e: &Editor, i: usize, l: Lang, acts: &mut Vec<Act>) {
    let Some(q) = e.queries.get(i) else { return };
    let mut item = |ui: &mut Ui, label: &str, ok: bool, why: &str, act: Act| {
        if menu_item(ui, label, ok, why) && ok {
            if e.selected != Some(i) {
                acts.push(Act::Query(i));
            }
            acts.push(act);
            ui.close();
        }
    };
    let busy = busy_text(l);
    item(
        ui,
        l.t("Create function", "Créer une fonction"),
        !e.busy && !q.parameter,
        if e.busy {
            busy
        } else {
            l.t(
                "A function is made from a query, not a parameter.",
                "Une fonction se crée à partir d'une requête, pas d'un paramètre.",
            )
        },
        Act::CreateFunction,
    );
    if q.parameter {
        item(
            ui,
            l.t("Convert to query", "Convertir en requête"),
            !e.busy,
            busy,
            Act::Convert(false),
        );
    } else {
        item(
            ui,
            l.t("Convert to parameter", "Convertir en paramètre"),
            !e.busy && !q.load,
            if e.busy {
                busy
            } else {
                l.t(
                    "A parameter is not loaded: turn off Enable load first.",
                    "Un paramètre n'est pas chargé : désactivez d'abord Activer le chargement.",
                )
            },
            Act::Convert(true),
        );
    }
}

/// The queries list's Paste: a new query of the clipboard's text (a query's Copy). The menu reads
/// the clipboard where the shell can; elsewhere it is greyed and says to press Ctrl+V in the
/// list, which pastes from the paste event.
fn query_paste(ui: &mut Ui, e: &Editor, l: Lang, acts: &mut Vec<Act>) {
    let ok = !e.busy && e.clipboard;
    let why = if e.busy {
        busy_text(l)
    } else {
        l.t(
            "This window cannot read the clipboard from a menu: select a query in the list and press Ctrl+V.",
            "Cette fenêtre ne peut pas lire le presse-papiers depuis un menu : sélectionnez une requête dans la liste et appuyez sur Ctrl+V.",
        )
    };
    let r = widgets::small_button(ui, Icon::Paste, l.t("Paste", "Coller"), ok, false)
        .on_hover_text(l.t(
            "A new query of the text copied (Ctrl+V in the list)",
            "Une nouvelle requête du texte copié (Ctrl+V dans la liste)",
        ))
        .why(ok, why);
    if r.clicked() && ok {
        acts.push(Act::PasteMenu);
        ui.close();
    }
}

/// A query's Move up and Move down among the queries of its group, greyed at the group's ends.
fn query_order_items(ui: &mut Ui, e: &Editor, i: usize, l: Lang, acts: &mut Vec<Act>) {
    for (up, label, end) in [
        (
            true,
            l.t("Move up", "Monter"),
            l.t(
                "This is the first query of its group.",
                "C'est la première requête de son groupe.",
            ),
        ),
        (
            false,
            l.t("Move down", "Descendre"),
            l.t(
                "This is the last query of its group.",
                "C'est la dernière requête de son groupe.",
            ),
        ),
    ] {
        let there = query_neighbour(e, i, up).is_some();
        let ok = !e.busy && there;
        let why = if e.busy { busy_text(l) } else { end };
        if menu_item(ui, label, ok, why) && ok {
            acts.push(Act::MoveQuery(i, up));
            ui.close();
        }
    }
}

/// A query's Properties: its name, description, Enable load and Include in report refresh.
fn query_props_item(ui: &mut Ui, e: &Editor, i: usize, l: Lang, acts: &mut Vec<Act>) {
    let ok = !e.busy;
    let label = l.t("Properties…", "Propriétés…");
    if widgets::small_button(ui, Icon::Settings, label, ok, false)
        .why(ok, busy_text(l))
        .clicked()
        && ok
    {
        if e.selected != Some(i) {
            acts.push(Act::Query(i));
        }
        acts.push(Act::Props(i));
        ui.close();
    }
}

/// A query's Copy: its name and its M (the window's draft) on the clipboard.
fn query_copy(ui: &mut Ui, q: &Query, l: Lang) {
    if widgets::small_button(ui, Icon::Copy, l.t("Copy", "Copier"), true, false).clicked() {
        ui.ctx().copy_text(copied_query(&q.name, &q.draft));
        ui.close();
    }
}

/// A query's Advanced editor: selects the query and opens its whole M.
fn query_advanced(ui: &mut Ui, e: &Editor, i: usize, l: Lang, acts: &mut Vec<Act>) {
    let ok = !e.busy;
    let label = l.t("Advanced editor", "Éditeur avancé");
    let r = widgets::small_button(ui, Icon::Edit, label, ok, false).why(ok, busy_text(l));
    if r.clicked() && ok {
        if e.selected != Some(i) {
            acts.push(Act::Query(i));
        }
        acts.push(Act::Advanced);
        ui.close();
    }
}

/// Move to group and Enable load of a query's menu. Both wait in the window (the query marked
/// changed) until Close & Apply writes them; closing without applying drops them.
fn group_menu(ui: &mut Ui, e: &Editor, i: usize, l: Lang, acts: &mut Vec<Act>) {
    let Some(q) = e.queries.get(i) else { return };
    let in_model = !e.busy;
    let why = busy_text(l);
    let _ = ui
        .add_enabled_ui(in_model, |ui| {
            ui.menu_button(l.t("Move to group", "Déplacer vers le groupe"), |ui| {
                for g in &e.groups {
                    let here = in_group(q, g);
                    let r = widgets::small_button(ui, Icon::Folder, &clip(g, 60), !here, here).why(
                        !here,
                        l.t("The query is in this group.", "La requête est dans ce groupe."),
                    );
                    if r.clicked() && !here {
                        acts.push(Act::MoveTo(i, Some(g.clone())));
                        ui.close();
                    }
                }
                if widgets::small_button(ui, Icon::Plus, l.t("New group…", "Nouveau groupe…"), true, false)
                    .clicked()
                {
                    acts.push(Act::GroupField(GroupEdit::MoveNew(i)));
                    ui.close();
                }
                if q.group.is_some()
                    && widgets::small_button(
                        ui,
                        Icon::Delete,
                        l.t("Out of groups", "Hors des groupes"),
                        true,
                        false,
                    )
                    .clicked()
                {
                    acts.push(Act::MoveTo(i, None));
                    ui.close();
                }
            });
        })
        .response
        .why_disabled(why);
    let can_load = in_model && !q.parameter;
    let mut load = q.load;
    let r = ui
        .add_enabled(
            can_load,
            egui::Checkbox::new(&mut load, l.t("Enable load", "Activer le chargement")),
        )
        .on_hover_text(l.t(
            "On: the query loads into the model as a table. Off: it stays a query other queries can use",
            "Activé : la requête est chargée dans le modèle comme table. Désactivé : elle reste une requête que d'autres requêtes peuvent utiliser",
        ))
        .why_disabled(if q.parameter {
            l.t("A parameter is not loaded", "Un paramètre n'est pas chargé")
        } else {
            why
        });
    if r.changed() && can_load {
        acts.push(Act::SetLoad(i, load));
        ui.close();
    }
    // Include in report refresh: only a loaded query takes part in a refresh
    let can_include = in_model && q.load && !q.parameter;
    let mut include = q.include && q.load;
    let r = ui
        .add_enabled(
            can_include,
            egui::Checkbox::new(
                &mut include,
                l.t("Include in report refresh", "Inclure dans l'actualisation du rapport"),
            ),
        )
        .on_hover_text(l.t(
            "On: Refresh refreshes this query's table. Off: Refresh leaves it as it is; refreshing the table by name still does",
            "Activé : Actualiser actualise la table de cette requête. Désactivé : Actualiser la laisse telle quelle ; actualiser la table par son nom le fait toujours",
        ))
        .why_disabled(if q.load {
            why
        } else {
            l.t(
                "A query that is not loaded takes no part in a refresh",
                "Une requête non chargée ne participe pas à l'actualisation",
            )
        });
    if r.changed() && can_include {
        acts.push(Act::SetInclude(i, include));
        ui.close();
    }
}

fn steps_pane(ui: &mut Ui, e: &mut Editor, l: Lang, t: &Tokens, h: f32, acts: &mut Vec<Act>) {
    ui.vertical(|ui| {
        ui.set_width(230.0);
        ui.set_height(h);
        ui.label(RichText::new(l.t("Applied steps", "Étapes appliquées")).font(theme::bold(13.0)));
        let rows: Vec<StepRow> = e
            .selected
            .and_then(|i| e.queries.get(i))
            .and_then(|q| q.steps.clone())
            .unwrap_or_default();
        let folding = e
            .selected
            .and_then(|i| e.queries.get(i))
            .and_then(|q| q.folding.clone());
        let busy = e.busy;
        egui::ScrollArea::vertical()
            .id_salt("bicraft-pq-steps")
            // the selected step's commands keep their place under a long list
            .max_height((h - 200.0).clamp(60.0, 320.0))
            .show(ui, |ui| {
                for (i, r) in rows.iter().enumerate() {
                    let on = e.step.as_deref() == Some(r.name.as_str());
                    // the step's description (Properties), else the function it calls
                    let tip = r
                        .description
                        .as_deref()
                        .or(r.function.as_deref())
                        .map(|d| clip(d, 400))
                        .unwrap_or_default();
                    let fold = match &folding {
                        Some(Ok(f)) if some_fold(f) => f.iter().find(|x| x.name == r.name).cloned(),
                        _ => None,
                    };
                    let resp = ui
                        .horizontal(|ui| {
                            // a long name takes a second line rather than pass under the indicator
                            let mark = fold.as_ref().map_or(0.0, |f| fold_w(ui, f, l, t));
                            let room = (ui.available_width() - mark).max(60.0);
                            let resp = ui
                                .scope(|ui| {
                                    ui.set_max_width(room);
                                    ui.add(egui::Button::selectable(on, clip(&r.name, 200)).wrap())
                                })
                                .inner;
                            if let Some(f) = &fold {
                                // a column of indicators at the pane's right edge
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    fold_badge(ui, f, l, t)
                                });
                            }
                            resp
                        })
                        .inner;
                    let resp = if tip.is_empty() {
                        resp
                    } else {
                        resp.on_hover_text(tip)
                    };
                    if resp.clicked() && !on {
                        acts.push(Act::Step(r.name.clone()));
                    }
                    crate::keyboard::context_menu(&resp, |ui| {
                        step_edit_menu(ui, r, (on, busy, i), rows.len(), l, acts);
                        ui.separator();
                        step_menu(ui, &r.name, fold.as_ref(), l, t, acts)
                    });
                }
            });
        if let Some(Err(err)) = &folding {
            ui.label(
                RichText::new(crate::tr!(
                    l,
                    "Folding indicators: {error}",
                    "Indicateurs de pliage : {error}",
                    error = clip(err, 200)
                ))
                .color(t.text_dim),
            );
        }
        let Some(step) = e.step.clone() else { return };
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("bicraft-pq-step-tools")
            .auto_shrink([false, true])
            .show(ui, |ui| step_tools_ui(ui, e, &rows, step, l, t, acts));
    });
}

/// The commands of the step shown, under the list: its properties and name fields when asked.
fn step_tools_ui(
    ui: &mut Ui,
    e: &mut Editor,
    rows: &[StepRow],
    step: String,
    l: Lang,
    t: &Tokens,
    acts: &mut Vec<Act>,
) {
    let busy = e.busy;
    if e.step_props.is_some() {
        step_props_ui(ui, e, busy, l, acts);
    }
    match e.rename.as_mut() {
        Some(new_name) => {
            let caption = l.t("New step name", "Nouveau nom d'étape");
            let cancel = widgets::part(ui, caption, |ui| {
                let mut cancel = false;
                let r = ui.label(caption);
                ui.add(
                    crate::text_box::TextEdit::singleline(new_name)
                        .char_limit(256)
                        .desired_width(200.0),
                )
                .labelled_by(r.id);
                let name = new_name.clone();
                ui.horizontal(|ui| {
                    let ok = !busy && !name.trim().is_empty() && name != step;
                    if ui
                        .add_enabled(ok, egui::Button::new(l.t("Rename", "Renommer")))
                        .why(
                            ok,
                            if busy {
                                busy_text(l)
                            } else {
                                l.t("Type another name first.", "Saisissez d'abord un autre nom.")
                            },
                        )
                        .clicked()
                    {
                        acts.push(Act::Rename(name.trim().to_string()));
                    }
                    cancel = ui.button(l.t("Cancel", "Annuler")).clicked();
                });
                cancel
            });
            if cancel {
                e.rename = None;
            }
        }
        None => {
            if widgets::small_button(
                ui,
                Icon::Rename,
                l.t("Rename step", "Renommer l'étape"),
                !busy,
                false,
            )
            .why(!busy, busy_text(l))
            .clicked()
                && !busy
            {
                e.rename = Some(step.clone());
            }
        }
    }
    let many = rows.len() > 1;
    let del = widgets::small_button(
        ui,
        Icon::Delete,
        l.t("Delete step", "Supprimer l'étape"),
        !busy && many,
        false,
    );
    let del = if many {
        del.why(!busy, busy_text(l))
    } else {
        del.on_hover_text(l.t(
            "A query keeps at least one step.",
            "Une requête garde au moins une étape.",
        ))
    };
    if del.clicked() && !busy && many {
        acts.push(Act::Remove(step.clone()));
    }
    let gear = !busy
        && rows
            .iter()
            .find(|r| r.name == step)
            .and_then(|r| r.settings.as_ref())
            .is_some_and(|v| crate::pq_tabs::has_settings(v, l));
    if widgets::small_button(
        ui,
        Icon::Settings,
        l.t("Step settings", "Paramètres de l'étape"),
        gear,
        false,
    )
    .on_hover_text(if gear {
        l.t(
            "Change the values this step was written with",
            "Modifier les valeurs avec lesquelles cette étape a été écrite",
        )
    } else if busy {
        busy_text(l)
    } else {
        l.t(
            "This step has no settings: change its formula.",
            "Cette étape n'a pas de paramètres : modifiez sa formule.",
        )
    })
    .clicked()
        && gear
    {
        acts.push(Act::Settings(step.clone()));
    }
    if widgets::small_button(
        ui,
        Icon::Plus,
        l.t("Insert step after", "Insérer une étape après"),
        !busy,
        false,
    )
    .why(!busy, busy_text(l))
    .clicked()
        && !busy
    {
        acts.push(Act::InsertAfter);
    }
    ui.add_space(6.0);
    ui.label(
        RichText::new(l.t(
            "Each transform adds a step after the step shown.",
            "Chaque transformation ajoute une étape après l'étape affichée.",
        ))
        .color(t.text_dim),
    );
}

/// A step's Properties: its name and description (the `//` lines above it in the query's M), sent
/// on OK by `query.edit_step`; Escape or Cancel closes it.
fn step_props_ui(ui: &mut Ui, e: &mut Editor, busy: bool, l: Lang, acts: &mut Vec<Act>) {
    let Some(p) = e.step_props.as_mut() else { return };
    let mut close = ui.input(|i| i.key_pressed(egui::Key::Escape));
    let title = l.t("Step properties", "Propriétés de l'étape");
    ui.label(RichText::new(title).font(theme::bold(12.0)));
    let footer = widgets::part(ui, title, |ui| {
        let r = ui.label(l.t("Name", "Nom"));
        let name = ui
            .add(
                crate::text_box::TextEdit::singleline(&mut p.name)
                    .char_limit(256)
                    .desired_width(200.0),
            )
            .labelled_by(r.id);
        if std::mem::take(&mut p.focus) {
            name.request_focus();
        }
        let r = ui.label(l.t("Description", "Description"));
        description_field(ui, &mut p.description, 200.0, r.id);
        let primary = widgets::Primary {
            label: l.t("OK", "OK"),
            enabled: !busy && !p.name.trim().is_empty(),
            why: l.t("A step needs a name.", "Une étape a besoin d'un nom."),
        };
        widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {})
    });
    if footer.ok() {
        acts.push(Act::StepPropsOk);
    }
    close |= footer.cancel.clicked();
    if close {
        e.step_props = None;
    }
}

/// A description's field, `w` wide: three lines, six at most, then it scrolls.
fn description_field(ui: &mut Ui, text: &mut String, w: f32, label: egui::Id) {
    let h = ui.text_style_height(&egui::TextStyle::Body) * 6.0;
    egui::ScrollArea::vertical()
        .id_salt("bicraft-pq-description")
        .max_height(h)
        .min_scrolled_height(h)
        .show(ui, |ui| {
            ui.add(
                crate::text_box::TextEdit::multiline(text)
                    .char_limit(10_000)
                    .desired_rows(3)
                    .desired_width(w),
            )
            .labelled_by(label);
        });
}

/// A folding indicator's icon, colour and words (English, French): never the colour alone.
fn fold_look(folding: &str, t: &Tokens) -> (Icon, egui::Color32, &'static str, &'static str) {
    match folding {
        "folded" => (Icon::Check, t.ok, "Folded", "Pliée"),
        "partial" => (Icon::Layers, t.warn, "Partially folded", "Partiellement pliée"),
        "not_folded" => (Icon::Close, t.text_dim, "Not folded", "Non pliée"),
        _ => (Icon::Help, t.text_dim, "Unknown", "Inconnu"),
    }
}

/// What a folding indicator means, for somebody who never heard of folding.
fn fold_means(folding: &str, l: Lang) -> &'static str {
    match folding {
        "folded" => l.t(
            "The source does this step: only its result is sent to BIcraft.",
            "La source fait cette étape : seul son résultat est envoyé à BIcraft.",
        ),
        "partial" => l.t(
            "The source does a part of the query up to this step, and BIcraft does the rest over the rows it receives.",
            "La source fait une partie de la requête jusqu'à cette étape, et BIcraft fait le reste sur les lignes reçues.",
        ),
        "not_folded" => l.t(
            "BIcraft does this step itself, over the rows it has read: the source is not asked to.",
            "BIcraft fait cette étape lui-même, sur les lignes qu'il a lues : elle n'est pas demandée à la source.",
        ),
        _ => l.t(
            "BIcraft could not tell which part of the query the source does.",
            "BIcraft n'a pas pu savoir quelle partie de la requête la source fait.",
        ),
    }
}

/// The folding indicator of a step, laid out right to left: a word, then its icon before it,
/// with why on hover.
fn fold_badge(ui: &mut Ui, f: &Fold, l: Lang, t: &Tokens) {
    let (icon, ink, en, fr) = fold_look(&f.folding, t);
    let word = ui.label(RichText::new(l.t(en, fr)).font(theme::font(11.0)).color(ink));
    let mut why = fold_means(&f.folding, l).to_string();
    // the evaluation's own error; the other reasons say the same as the words above
    if f.folding == "unknown" && !f.reason.is_empty() {
        why.push('\n');
        why.push_str(&f.reason);
    }
    word.on_hover_text(why);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
    icons::paint(ui.painter(), rect, icon, ink, false);
}

/// The width [`fold_badge`] takes, with the space before it.
fn fold_w(ui: &Ui, f: &Fold, l: Lang, t: &Tokens) -> f32 {
    let (_, ink, en, fr) = fold_look(&f.folding, t);
    let word = ui.fonts_mut(|x| x.layout_no_wrap(l.t(en, fr).to_string(), theme::font(11.0), ink));
    word.size().x + 12.0 + 2.0 * ui.spacing().item_spacing.x
}

/// A step's Edit settings, Rename, Delete, Delete until end, Insert step after, Move up and Move
/// down, as the buttons under the list do on the step shown: the step right-clicked is shown
/// first. `(on, busy, i)`: whether it is the step shown, the window busy, its place among the
/// query's `n` steps.
fn step_edit_menu(
    ui: &mut Ui,
    r: &StepRow,
    (on, busy, i): (bool, bool, usize),
    n: usize,
    l: Lang,
    acts: &mut Vec<Act>,
) {
    let many = n > 1;
    let gear = r
        .settings
        .as_ref()
        .is_some_and(|v| crate::pq_tabs::has_settings(v, l));
    let mut item = |ui: &mut Ui, label: &str, ok: bool, why: &str, act: Act| {
        if menu_item(ui, label, ok, why) && ok {
            if !on {
                acts.push(Act::Step(r.name.clone()));
            }
            acts.push(act);
            ui.close();
        }
    };
    let why_busy = busy_text(l);
    item(
        ui,
        l.t("Edit settings", "Modifier les paramètres"),
        !busy && gear,
        if busy {
            why_busy
        } else {
            l.t(
                "This step has no settings: change its formula.",
                "Cette étape n'a pas de paramètres : modifiez sa formule.",
            )
        },
        Act::Settings(r.name.clone()),
    );
    item(
        ui,
        l.t("Rename", "Renommer"),
        !busy,
        why_busy,
        Act::StartStepRename,
    );
    let del = if busy {
        why_busy
    } else {
        l.t(
            "A query keeps at least one step.",
            "Une requête garde au moins une étape.",
        )
    };
    item(
        ui,
        l.t("Delete", "Supprimer"),
        !busy && many,
        del,
        Act::Remove(r.name.clone()),
    );
    let first = if busy {
        why_busy
    } else {
        l.t(
            "A query keeps at least one step: this is its first.",
            "Une requête garde au moins une étape : c'est sa première.",
        )
    };
    item(
        ui,
        l.t("Delete until end", "Supprimer jusqu'à la fin"),
        !busy && i > 0,
        first,
        Act::RemoveUntilEnd(r.name.clone()),
    );
    item(
        ui,
        l.t("Insert step after", "Insérer une étape après"),
        !busy,
        why_busy,
        Act::InsertAfter,
    );
    let up_why = if busy {
        why_busy
    } else if i == 0 {
        l.t("This is the first step.", "C'est la première étape.")
    } else {
        l.t(
            "This step reads the step above it, which reads no step before it.",
            "Cette étape lit l'étape au-dessus, qui ne lit aucune étape avant elle.",
        )
    };
    item(
        ui,
        l.t("Move up", "Monter"),
        !busy && r.move_up,
        up_why,
        Act::Move(r.name.clone(), "up"),
    );
    let down_why = if busy {
        why_busy
    } else if i + 1 >= n {
        l.t("This is the last step.", "C'est la dernière étape.")
    } else {
        l.t(
            "The next step reads this one, which reads no step before it.",
            "L'étape suivante lit celle-ci, qui ne lit aucune étape avant elle.",
        )
    };
    item(
        ui,
        l.t("Move down", "Descendre"),
        !busy && r.move_down,
        down_why,
        Act::Move(r.name.clone(), "down"),
    );
    item(
        ui,
        l.t("Extract previous", "Extraire les étapes précédentes"),
        !busy && i > 0,
        first_extract(busy, l),
        Act::Extract(r.name.clone()),
    );
    item(
        ui,
        l.t("Properties…", "Propriétés…"),
        !busy,
        why_busy,
        Act::StepProps(r.name.clone()),
    );
}

/// Why Extract previous is greyed: the window busy, else the first step.
fn first_extract(busy: bool, l: Lang) -> &'static str {
    if busy {
        busy_text(l)
    } else {
        l.t(
            "No step comes before the first step.",
            "Aucune étape ne précède la première.",
        )
    }
}

/// A step's context menu: View native query, greyed out with why when the step does not fold.
fn step_menu(ui: &mut Ui, step: &str, fold: Option<&Fold>, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let ok = fold.is_some_and(|f| f.native);
    let label = l.t("View native query", "Afficher la requête native");
    let why = match fold {
        None => l.t(
            "The folding indicators are being read.",
            "Les indicateurs de pliage sont en cours de lecture.",
        ),
        Some(f) if f.folding == "folded" => l.t(
            "This step is a navigation table: no query is sent yet.",
            "Cette étape est une table de navigation : aucune requête n'est encore envoyée.",
        ),
        Some(f) if f.folding == "unknown" => l.t(
            "The folding of this step is unknown.",
            "Le pliage de cette étape est inconnu.",
        ),
        Some(_) => l.t(
            "This step does not fold: BIcraft runs it, not the source.",
            "Cette étape n'est pas pliée : BIcraft l'exécute, pas la source.",
        ),
    };
    let b = ui.add_enabled(ok, egui::Button::new(label)).why(ok, why);
    if b.clicked() {
        acts.push(Act::Native(step.to_string()));
        ui.close();
    }
    if ui.button(l.t("Diagnose step", "Diagnostiquer l'étape")).clicked() {
        acts.push(Act::Diagnose(step.to_string()));
        ui.close();
    }
    if !ok {
        ui.label(RichText::new(why).font(theme::font(11.0)).color(t.text_dim));
    }
}

/// View native query: the step's query as the source would be sent it, read-only.
fn native_ui(ui: &mut Ui, n: &NativeView, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    widgets::card(t).show(ui, |ui| {
        ui.label(
            RichText::new(crate::tr!(
                l,
                "Native query — {step}",
                "Requête native — {step}",
                step = clip(&n.step, 60)
            ))
            .font(theme::bold(13.0)),
        );
        match &n.text {
            None => {
                ui.label(RichText::new(l.t("Reading…", "Lecture…")).color(t.text_dim));
            }
            Some(Ok((text, kind))) => {
                let what = if kind == "url" {
                    l.t(
                        "The URL BIcraft sends to the source for this step (read-only):",
                        "L'URL que BIcraft envoie à la source pour cette étape (lecture seule) :",
                    )
                } else {
                    l.t(
                        "The query BIcraft sends to the source for this step (read-only):",
                        "La requête que BIcraft envoie à la source pour cette étape (lecture seule) :",
                    )
                };
                let r = ui.label(RichText::new(what).color(t.text_dim));
                let mut shown = text.as_str();
                egui::ScrollArea::vertical()
                    .id_salt("bicraft-pq-native")
                    .max_height(160.0)
                    .show(ui, |ui| {
                        ui.add(
                            crate::text_box::TextEdit::multiline(&mut shown)
                                .font(egui::TextStyle::Monospace)
                                .code(crate::bidi_code::Code::Dax)
                                .desired_width(f32::INFINITY)
                                .desired_rows(3),
                        )
                        .labelled_by(r.id);
                    });
            }
            Some(Err(why)) => {
                ui.label(RichText::new(format!("⚠ {}", clip(why, 400))).color(t.warn));
            }
        }
        if ui
            .button(l.t("Close native query", "Fermer la requête native"))
            .clicked()
        {
            acts.push(Act::CloseNative);
        }
    });
}

/// Diagnose step: BIcraft's own time, the rows, and each request sent to a source.
fn diagnosis_ui(ui: &mut Ui, d: &DiagView, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    widgets::card(t).show(ui, |ui| {
        ui.label(
            RichText::new(crate::tr!(
                l,
                "Diagnostics — {step}",
                "Diagnostics — {step}",
                step = clip(&d.step, 60)
            ))
            .font(theme::bold(13.0)),
        );
        match &d.result {
            None => {
                ui.label(
                    RichText::new(l.t("Running the query…", "Exécution de la requête…")).color(t.text_dim),
                );
            }
            Some(Err(why)) => {
                ui.label(RichText::new(format!("⚠ {}", clip(why, 400))).color(t.warn));
            }
            Some(Ok(x)) => {
                let rows = x.rows.map_or_else(|| "—".to_string(), |r| r.to_string());
                ui.label(crate::tr!(
                    l,
                    "BIcraft's time: {ms} ms · rows: {rows} · source requests: {requests}",
                    "Temps de BIcraft : {ms} ms · lignes : {rows} · requêtes à la source : {requests}",
                    ms = x.elapsed_ms,
                    rows,
                    requests = x.requests.len()
                ));
                if let Some(err) = &x.error {
                    ui.label(RichText::new(format!("⚠ {}", clip(err, 400))).color(t.warn));
                }
                egui::ScrollArea::vertical()
                    .id_salt("bicraft-pq-diagnosis")
                    .max_height(140.0)
                    .show(ui, |ui| {
                        for (kind, connector, rows, ms, text) in &x.requests {
                            let what = if kind == "list" {
                                l.t("list", "liste")
                            } else {
                                l.t("query", "requête")
                            };
                            ui.label(
                                RichText::new(format!(
                                    "{connector} · {what} · {} · {ms} ms — {}",
                                    crate::trn!(
                                        l,
                                        rows,
                                        ["{n} row", "{n} rows"],
                                        ["{n} ligne", "{n} lignes"]
                                    ),
                                    clip(text, 300)
                                ))
                                .monospace(),
                            );
                        }
                    });
            }
        }
        if ui
            .button(l.t("Close diagnostics", "Fermer les diagnostics"))
            .clicked()
        {
            acts.push(Act::CloseDiagnosis);
        }
    });
}

/// Under a preview's M error: the step where it starts (a button shows it), the cell and its
/// value, the step's M, and the suggested fix (G124).
fn error_context_ui(ui: &mut Ui, c: &ErrorContext, shown: &str, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    widgets::card(t).show(ui, |ui| {
        ui.label(
            RichText::new(l.t("Where the error starts", "Où l'erreur commence")).font(theme::bold(13.0)),
        );
        ui.horizontal(|ui| {
            ui.label(crate::tr!(
                l,
                "Step: {step}",
                "Étape : {step}",
                step = clip(&c.step, 60)
            ));
            if c.step != shown {
                let label = crate::tr!(
                    l,
                    "Show step {step}",
                    "Afficher l'étape {step}",
                    step = clip(&c.step, 60)
                );
                let r = ui.button(&label);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
                if r.clicked() {
                    acts.push(Act::Step(c.step.clone()));
                }
            }
        });
        if let Some(row) = c.row {
            let mut at = crate::tr!(l, "Row {row}", "Ligne {row}", row = row.saturating_add(1));
            if let Some(col) = &c.column {
                at.push_str(&crate::tr!(
                    l,
                    ", column “{col}”",
                    ", colonne “{col}”",
                    col = clip(col, 60)
                ));
            }
            if let Some(v) = &c.value {
                at.push_str(&crate::tr!(l, ", value read: {v}", ", valeur lue : {v}", v));
            }
            ui.label(at);
        }
        if !c.expression.is_empty() {
            let head = match c.line {
                Some(n) => crate::tr!(l, "The step's M (line {n}):", "Le M de l'étape (ligne {n}) :", n),
                None => l.t("The step's M:", "Le M de l'étape :").to_string(),
            };
            ui.label(RichText::new(head).color(t.text_dim));
            egui::ScrollArea::vertical()
                .id_salt("bicraft-pq-error-m")
                .max_height(90.0)
                .show(ui, |ui| {
                    ui.label(RichText::new(clip(&c.expression, 400)).monospace())
                });
        }
        let fix = c.fix(l);
        if !fix.is_empty() {
            ui.label(RichText::new(l.t("Suggested fix", "Correction suggérée")).font(theme::bold(13.0)));
            ui.label(fix);
        }
    });
}

/// A cell of a preview as text.
pub(crate) fn cell(v: &Value, l: Lang) -> String {
    match v {
        Value::Null => "null".into(),
        Value::String(s) => clip(s, MAX_CELL),
        Value::Bool(b) => if *b {
            l.t("True", "Vrai")
        } else {
            l.t("False", "Faux")
        }
        .to_string(),
        other => clip(&other.to_string(), MAX_CELL),
    }
}

/// A column header's type badge, as the editor marks its columns.
fn type_badge(ty: &str) -> &'static str {
    match ty {
        "string" => "ABC",
        "int64" => "123",
        "double" | "decimal" => "1.2",
        "dateTime" => "DATE",
        "boolean" => "T/F",
        _ => "ABC123",
    }
}

/// An item of a column header's menu: disabled with its reason on hover, and the menu closes
/// when it is clicked.
fn menu_item(ui: &mut Ui, label: &str, ok: bool, why: &str) -> bool {
    let r = ui.add_enabled(ok, egui::Button::new(label));
    let r = if ok { r } else { r.why_disabled(why) };
    let hit = r.clicked() && ok;
    if hit {
        ui.close();
    }
    hit
}

/// A preview column header's menu (#36): the editor's column commands on `cols` (the picked
/// columns, in click order), each adding the step its ribbon button adds. The commands that read
/// one column are disabled when several are picked.
fn header_menu(ui: &mut Ui, e: &Editor, cols: &[String], l: Lang, acts: &mut Vec<Act>) {
    let ready = !e.busy && !e.live.shown && e.step.is_some() && e.advanced.is_none() && !cols.is_empty();
    let one = ready && cols.len() == 1;
    let first = cols.first().cloned().unwrap_or_default();
    let busy = columns_wait(e, l);
    let why_one = if ready {
        l.t(
            "Works on one column: pick only one.",
            "Agit sur une seule colonne : n'en choisissez qu'une.",
        )
    } else {
        busy
    };
    if menu_item(ui, l.t("Copy", "Copier"), !cols.is_empty(), busy) {
        acts.push(Act::Copy(cols.to_vec()));
    }
    ui.separator();
    if menu_item(ui, l.t("Remove columns", "Supprimer les colonnes"), ready, busy) {
        acts.push(Act::Run(json!({"kind": "remove_columns", "columns": cols})));
    }
    if menu_item(
        ui,
        l.t("Remove other columns", "Supprimer les autres colonnes"),
        ready,
        busy,
    ) {
        acts.push(Act::Run(json!({"kind": "keep_columns", "columns": cols})));
    }
    if menu_item(ui, l.t("Duplicate column", "Dupliquer la colonne"), one, why_one) {
        acts.push(Act::Run(json!({"kind": "duplicate_column", "column": first})));
    }
    if menu_item(
        ui,
        l.t(
            "Add column from examples…",
            "Ajouter une colonne à partir d'exemples…",
        ),
        ready,
        busy,
    ) {
        acts.push(Act::Form(Form::Examples(pq_forms::Examples::new(cols.to_vec()))));
    }
    let files = one && binary(e, &first);
    if menu_item(
        ui,
        l.t("Combine files…", "Combiner les fichiers…"),
        files,
        if one { crate::pq_combine::why(l) } else { why_one },
    ) {
        acts.push(Act::Form(crate::pq_combine::form(first.clone())));
    }
    ui.separator();
    if menu_item(
        ui,
        l.t("Remove duplicates", "Supprimer les doublons"),
        ready,
        busy,
    ) {
        acts.push(Act::Run(json!({"kind": "remove_duplicates", "columns": cols})));
    }
    if menu_item(ui, l.t("Remove errors", "Supprimer les erreurs"), ready, busy) {
        acts.push(Act::Run(json!({"kind": "remove_errors", "columns": cols})));
    }
    if menu_item(ui, l.t("Sort ascending", "Tri croissant"), one, why_one) {
        acts.push(Act::Run(
            json!({"kind": "sort", "columns": [{"column": first, "descending": false}]}),
        ));
    }
    if menu_item(ui, l.t("Sort descending", "Tri décroissant"), one, why_one) {
        acts.push(Act::Run(
            json!({"kind": "sort", "columns": [{"column": first, "descending": true}]}),
        ));
    }
    ui.separator();
    let r = ui.add_enabled_ui(ready, |ui| {
        ui.menu_button(l.t("Change type", "Modifier le type"), |ui| {
            for x in TYPES {
                if ui.button(pick(l, x)).clicked() {
                    let c: Vec<Value> = cols.iter().map(|c| json!({"column": c, "type": x.0})).collect();
                    acts.push(Act::Run(json!({"kind": "change_type", "columns": c})));
                    ui.close();
                }
            }
            if crate::pq_columns::using_locale(ui, l) {
                acts.push(Act::Form(crate::pq_columns::locale_form(e, cols)));
            }
        })
    });
    if !ready {
        r.inner.response.why_disabled(busy);
    }
    if menu_item(ui, l.t("Replace values…", "Remplacer les valeurs…"), ready, busy) {
        acts.push(Act::Form(Form::Replace {
            find: String::new(),
            replace: String::new(),
        }));
    }
    if menu_item(ui, l.t("Split column…", "Fractionner la colonne…"), one, why_one) {
        acts.push(Act::of(crate::pq_tabs::split_delimiter(&first, l)));
    }
    if menu_item(
        ui,
        l.t(
            "Split by number of characters…",
            "Fractionner par nombre de caractères…",
        ),
        one,
        why_one,
    ) {
        acts.push(Act::of(crate::pq_tabs::split_length(&first, l)));
    }
    let r = ui.add_enabled_ui(one, |ui| {
        ui.menu_button(l.t("Split where", "Fractionner où"), |ui| {
            let mut more = Vec::new();
            crate::pq_columns::split_items(ui, e, &first, l, &mut more);
            acts.extend(more.into_iter().map(Act::of));
        })
    });
    if !one {
        r.inner.response.why_disabled(why_one);
    }
    if menu_item(ui, l.t("Replace errors…", "Remplacer les erreurs…"), ready, busy) {
        acts.push(Act::of(crate::pq_tabs::replace_errors(cols, l)));
    }
    if menu_item(
        ui,
        l.t("Detect data type", "Détecter le type de données"),
        ready,
        busy,
    ) {
        acts.push(Act::Detect(cols.to_vec()));
    }
    if menu_item(ui, l.t("Group by…", "Regrouper par…"), ready, busy) {
        acts.push(Act::Form(group_form(l)));
    }
    if menu_item(ui, l.t("Fill down", "Remplir vers le bas"), ready, busy) {
        acts.push(Act::Run(json!({"kind": "fill_down", "columns": cols})));
    }
    if menu_item(ui, l.t("Fill up", "Remplir vers le haut"), ready, busy) {
        acts.push(Act::Run(json!({"kind": "fill_up", "columns": cols})));
    }
    if menu_item(ui, l.t("Unpivot columns", "Dépivoter les colonnes"), ready, busy) {
        acts.push(Act::Run(
            json!({"kind": "unpivot", "columns": cols, "other": false}),
        ));
    }
    if menu_item(
        ui,
        l.t("Unpivot other columns", "Dépivoter les autres colonnes"),
        ready,
        busy,
    ) {
        acts.push(Act::Run(
            json!({"kind": "unpivot", "columns": cols, "other": true}),
        ));
    }
    ui.separator();
    if menu_item(ui, l.t("Rename column…", "Renommer la colonne…"), one, why_one) {
        acts.push(Act::Form(Form::Rename {
            column: first.clone(),
            new_name: first.clone(),
        }));
    }
    for (to_start, label) in [
        (true, l.t("Move to beginning", "Déplacer au début")),
        (false, l.t("Move to end", "Déplacer à la fin")),
    ] {
        if menu_item(ui, label, ready, busy) {
            acts.push(Act::Run(crate::pq_tabs::move_step(e, to_start)));
        }
    }
    ui.separator();
    if menu_item(ui, l.t("Drill down", "Explorer"), one, why_one) {
        acts.push(Act::Run(json!({"kind": "to_list", "column": first.clone()})));
    }
    if menu_item(
        ui,
        l.t("Add as new query", "Ajouter en tant que nouvelle requête"),
        one,
        why_one,
    ) {
        acts.push(Act::ColumnQuery(first));
    }
}

/// Whether the rows shown hold files in `column`.
fn binary(e: &Editor, column: &str) -> bool {
    let Some(Ok(p)) = &e.preview else { return false };
    let at = p.columns.iter().position(|(n, _)| n == column);
    let first = at.and_then(|i| p.rows.first().and_then(|r| r.get(i)));
    first.and_then(Value::as_str) == Some("[Binary]")
}

/// A preview value as text, as a form takes it typed (null is empty).
pub(crate) fn value_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A preview cell's menu (#36): copy its value, filter its column by it with the filters of the
/// column's filter menu (the step the filter form adds once that value is typed; a date or
/// date/time as the value list writes it), or open Replace values with it.
fn cell_menu(ui: &mut Ui, e: &Editor, (column, ty): (&str, &str), v: &Value, l: Lang, acts: &mut Vec<Act>) {
    let ready = !e.busy && !e.live.shown && e.step.is_some() && e.advanced.is_none();
    let busy = columns_wait(e, l);
    let text = value_text(v);
    if ui.button(l.t("Copy", "Copier")).clicked() {
        ui.ctx().copy_text(text.clone());
        ui.close();
    }
    ui.separator();
    let kind = e
        .date_kinds
        .iter()
        .find(|(n, _)| n == column)
        .map(|(_, k)| k.as_str());
    // a duration may be typed as a number: its date_kind says it is not one
    let dated = ty == "dateTime" || kind.is_some();
    let (filters, why) = if !ready {
        (false, busy)
    } else if v.is_null() {
        (
            false,
            l.t(
                "The cell is empty (null): use the column's filter menu.",
                "La cellule est vide (null) : utilisez le menu de filtre de la colonne.",
            ),
        )
    } else if dated && !matches!(kind, Some("date" | "datetime")) {
        (
            false,
            l.t(
                "Only dates and date/times are filtered by value.",
                "Seules les dates et dates/heures sont filtrées par valeur.",
            ),
        )
    } else {
        (true, "")
    };
    let title = match ty {
        "int64" | "double" | "decimal" => l.t("Number filters", "Filtres numériques"),
        "string" => l.t("Text filters", "Filtres de texte"),
        _ => l.t("Filters", "Filtres"),
    };
    let shown = clip(&text, 40);
    let r = ui.add_enabled_ui(filters, |ui| {
        ui.menu_button(title, |ui| {
            for &i in filter_ops(ty) {
                let Some(op) = OPS.get(i) else { continue };
                if ui.button(format!("{} “{shown}”", pick(l, *op))).clicked() {
                    let step = if dated {
                        Ok(json!({"kind": "filter_rows", "column": column, "op": op.0,
                            "value": date_value(v, kind)}))
                    } else {
                        let value = text.clone();
                        form_step(
                            e,
                            &Form::Filter {
                                column: column.to_string(),
                                op: i,
                                value,
                            },
                        )
                    };
                    if let Ok(step) = step {
                        acts.push(Act::Run(step));
                    }
                    ui.close();
                }
            }
        })
    });
    if !filters {
        r.inner.response.why_disabled(why);
    }
    if menu_item(ui, l.t("Replace values…", "Remplacer les valeurs…"), ready, busy) {
        acts.push(Act::Form(Form::Replace {
            find: text,
            replace: String::new(),
        }));
    }
}

fn preview_ui(
    ui: &mut Ui,
    e: &mut Editor,
    elsewhere: Option<&'static str>,
    l: Lang,
    t: &Tokens,
    acts: &mut Vec<Act>,
) {
    // the columns of a formula not applied yet are not the step's: no command on them
    let busy = e.busy || e.live.shown;
    let why = columns_wait(e, l);
    let filtering = e.filter.as_ref().map(|f| f.column.clone());
    let Some(name) = e.step.clone() else {
        if e.busy {
            ui.spinner();
        } else {
            ui.label(RichText::new(l.t("Pick a query.", "Choisissez une requête.")).color(t.text_dim));
        }
        return;
    };
    let qname = e
        .selected
        .and_then(|i| e.queries.get(i))
        .map(|q| q.name.clone())
        .unwrap_or_default();
    ui.label(RichText::new(format!("{} › {}", clip(&qname, 60), clip(&name, 60))).font(theme::bold(14.0)));
    let picked: BTreeSet<String> = e.columns.iter().cloned().collect();
    let mut toggle: Option<(String, bool)> = None;
    let go_to = e.go_to.take();
    match &e.preview {
        None => {
            ui.spinner();
        }
        // a file of this computer, whose folder is still to be allowed
        Some(Err(_)) if needs_files(e) => {
            let text = elsewhere.unwrap_or(l.t(
                "The rows of this query are in a file this report may not read yet.",
                "Les lignes de cette requête sont dans un fichier que ce rapport ne peut pas encore lire.",
            ));
            let r = ui.label(RichText::new(text).color(t.text_dim));
            crate::keyboard::live_region(ui.ctx(), r.id, text);
            if elsewhere.is_none()
                && ui
                    .button(l.t("Allow access to files…", "Autoriser l'accès aux fichiers…"))
                    .clicked()
            {
                acts.push(Act::AllowFiles);
            }
        }
        Some(Err(err)) => {
            let text = format!("⚠ {}", clip(err, 800));
            let r = ui.label(RichText::new(&text).color(t.warn));
            // read out wherever the focus is: the error and the step where it starts
            let said = match &e.error_context {
                Some(c) => crate::tr!(
                    l,
                    "{text} Step: {step}",
                    "{text} Étape : {step}",
                    text,
                    step = c.step
                ),
                None => text.clone(),
            };
            crate::keyboard::live_region(ui.ctx(), r.id, &said);
            if crate::large_results::too_large(err)
                && ui
                    .button(l.t("Allow large results…", "Autoriser les grands résultats…"))
                    .clicked()
            {
                acts.push(Act::AllowLarge(err.clone()));
            }
            if let Some(c) = &e.error_context {
                error_context_ui(ui, c, &name, l, t, acts);
            }
        }
        Some(Ok(p)) => {
            // error values in the rows (shown as null): how many per column, where the first starts
            if !e.error_counts.is_empty() {
                let cols: Vec<String> = e
                    .error_counts
                    .iter()
                    .take(5)
                    .map(|(c, n)| format!("“{}” ({n})", clip(c, 40)))
                    .collect();
                let text = crate::tr!(
                    l,
                    "⚠ Error values in column {cols}",
                    "⚠ Valeurs d'erreur dans la colonne {cols}",
                    cols = cols.join(", ")
                );
                let r = ui.label(RichText::new(&text).color(t.warn));
                crate::keyboard::live_region(ui.ctx(), r.id, &text);
                if let Some(c) = &e.error_context {
                    error_context_ui(ui, c, &name, l, t, acts);
                }
            }
            let add = ui.input(|i| i.modifiers.command || i.modifiers.shift);
            // the column profile's pane and the profiling status line below the grid
            let below = if e.profile { PROFILE_H + 30.0 } else { 0.0 }
                + if e.step_diff { DIFF_H + 30.0 } else { 0.0 }
                + if e.profiling() { 26.0 } else { 0.0 }
                + if p.truncated { 20.0 } else { 0.0 }
                + 36.0 * p.cut.len().min(3) as f32;
            let profiled = match &e.profiled {
                Some(Ok(pr)) => Some(pr),
                _ => None,
            };
            egui::ScrollArea::both()
                .id_salt("bicraft-pq-preview")
                .auto_shrink([false, false])
                .max_height((ui.available_height() - below).max(80.0))
                .show(ui, |ui| {
                    // the Data view's grid: the header's band, a line under each row and after each
                    // column, numbers on the right
                    let band = ui.painter().add(egui::Shape::Noop);
                    let mut lefts = Vec::new();
                    let mut lines = Vec::new();
                    let grid = egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(6, 0))
                        .show(ui, |ui| {
                            egui::Grid::new("bicraft-pq-grid")
                                .spacing(egui::vec2(12.0, 0.0))
                                .min_row_height(crate::data_view::ROW_H)
                                .show(ui, |ui| {
                                    for (n, ty) in &p.columns {
                                        let on = picked.contains(n);
                                        let head = ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 2.0;
                                            let label = crate::tr!(
                                                l,
                                                "Change type of {n}",
                                                "Modifier le type de {n}",
                                                n
                                            );
                                            let r = ui.add_enabled_ui(!busy, |ui| {
                                                ui.menu_button(RichText::new(type_badge(ty)).small(), |ui| {
                                                    for x in TYPES {
                                                        if ui.button(pick(l, x)).clicked() {
                                                            acts.push(Act::Run(
                                                                json!({"kind": "change_type",
                                                        "columns": [{"column": n, "type": x.0}]}),
                                                            ));
                                                            ui.close();
                                                        }
                                                    }
                                                    if crate::pq_columns::using_locale(ui, l) {
                                                        let of = std::slice::from_ref(n);
                                                        acts.push(Act::GoTo(n.clone()));
                                                        acts.push(Act::Form(crate::pq_columns::locale_form(
                                                            e, of,
                                                        )));
                                                    }
                                                })
                                            });
                                            r.inner
                                                .response
                                                .on_hover_text(format!("{ty} · {label}"))
                                                .widget_info(|| {
                                                    egui::WidgetInfo::labeled(
                                                        egui::Role::Button,
                                                        !busy,
                                                        &label,
                                                    )
                                                });
                                            r.response.why(!busy, why);
                                            let r = ui
                                                .selectable_label(
                                                    on,
                                                    RichText::new(clip(n, MAX_CELL)).font(theme::bold(12.0)),
                                                )
                                                .on_hover_text(format!(
                                                    "{ty} · {}",
                                                    crate::chord_label::label(
                                                        l.t(
                                                            "click to pick, Ctrl+click to add",
                                                            "cliquez pour choisir, Ctrl+clic pour ajouter"
                                                        ),
                                                        ui.ctx().os(),
                                                    )
                                                ));
                                            if r.clicked() {
                                                toggle = Some((n.clone(), add));
                                            }
                                            // right click, Shift+F10 or the Menu key: the column commands
                                            // on the picked columns, or on this one alone when it was not
                                            // picked (#36)
                                            let cols = if on { e.columns.clone() } else { vec![n.clone()] };
                                            let menu = crate::keyboard::context_menu(&r, |ui| {
                                                header_menu(ui, e, &cols, l, acts)
                                            });
                                            if menu.is_some() && !on {
                                                toggle = Some((n.clone(), false));
                                            }
                                            let label = crate::tr!(l, "Filter {n}", "Filtrer {n}", n);
                                            let open = filtering.as_deref() == Some(n.as_str());
                                            let r =
                                                widgets::small_button(ui, Icon::ChevronDown, "", !busy, open)
                                                    .why(!busy, why)
                                                    .on_hover_text(&label);
                                            r.widget_info(|| {
                                                egui::WidgetInfo::labeled(egui::Role::Button, !busy, &label)
                                            });
                                            if r.clicked() && !busy {
                                                acts.push(Act::Filter(n.clone()));
                                            }
                                        });
                                        if go_to.as_deref() == Some(n.as_str()) {
                                            head.response.scroll_to_me(Some(egui::Align::Center));
                                        }
                                        lefts.push(head.response.rect.min.x);
                                    }
                                    ui.end_row();
                                    lines.push(ui.cursor().min.y);
                                    let of = |n: &str| {
                                        profiled.and_then(|pr| pr.columns.iter().find(|c| c.name == n))
                                    };
                                    if e.quality {
                                        for (n, _) in &p.columns {
                                            quality_cell(ui, n, of(n), l, t);
                                        }
                                        ui.end_row();
                                        lines.push(ui.cursor().min.y);
                                    }
                                    if e.distribution {
                                        for (n, _) in &p.columns {
                                            distribution_cell(ui, n, of(n), l, t);
                                        }
                                        ui.end_row();
                                        lines.push(ui.cursor().min.y);
                                    }
                                    for row in &p.rows {
                                        for (v, (n, ty)) in row.iter().zip(&p.columns) {
                                            let text = match v {
                                                Value::String(s) if e.look.whitespace => {
                                                    clip(&crate::pq_columns::marked(s), MAX_CELL)
                                                }
                                                v => cell(v, l),
                                            };
                                            let font = match e.look.monospaced {
                                                true => egui::FontId::monospace(12.0),
                                                false => theme::font(12.0),
                                            };
                                            let text = RichText::new(text).font(font);
                                            let text = if v.is_null() {
                                                text.color(t.text_faint)
                                            } else {
                                                text.color(t.text)
                                            };
                                            // focusable, for Shift+F10 and the Menu key
                                            let text = egui::Label::new(text).sense(egui::Sense::click());
                                            let r = if v.is_number() {
                                                let right = egui::Layout::right_to_left(egui::Align::Center);
                                                ui.with_layout(right, |ui| ui.add(text)).inner
                                            } else {
                                                ui.add(text)
                                            };
                                            // right click: the cell's menu, its column picked alone (#36)
                                            let menu = crate::keyboard::context_menu(&r, |ui| {
                                                cell_menu(ui, e, (n, ty), v, l, acts)
                                            });
                                            if menu.is_some() && e.columns != [n.as_str()] {
                                                toggle = Some((n.clone(), false));
                                            }
                                        }
                                        ui.end_row();
                                        lines.push(ui.cursor().min.y);
                                    }
                                });
                        });
                    let rect = grid.response.rect;
                    let line = egui::Stroke::new(1.0, t.separator);
                    if let Some(y) = lines.first() {
                        let head = egui::Rect::from_min_max(rect.min, egui::pos2(rect.max.x, *y));
                        ui.painter()
                            .set(band, egui::Shape::rect_filled(head, 2, t.chrome));
                    }
                    for y in &lines {
                        ui.painter().hline(rect.x_range(), y - 0.5, line);
                    }
                    for x in lefts.iter().skip(1).map(|x| x - 6.5).chain([rect.max.x - 0.5]) {
                        ui.painter().vline(x, rect.y_range(), line);
                    }
                });
            // Ctrl+C with columns picked, and no text being typed or selected
            let copy = ui.input(|i| i.events.iter().any(|x| matches!(x, egui::Event::Copy)));
            if copy
                && !e.columns.is_empty()
                && e.advanced.is_none()
                && !ui
                    .ctx()
                    .plugin::<egui::text_selection::LabelSelectionState>()
                    .lock()
                    .has_selection()
                && !ui
                    .memory(|m| m.focused())
                    .is_some_and(|id| egui::text_edit::TextEditState::load(ui.ctx(), id).is_some())
            {
                acts.push(Act::Copy(e.columns.clone()));
            }
            crate::get_data::cut_notes(ui, p, l, t.warn);
            if p.truncated {
                ui.label(
                    RichText::new(crate::tr!(
                        l,
                        "The first {max} rows.",
                        "Les {max} premières lignes.",
                        max = PREVIEW_ROWS
                    ))
                    .color(t.text_dim),
                );
            }
            if e.profiling() {
                profiling_status(ui, e, l, t, acts);
            }
            if e.profile {
                profile_pane(ui, e, l, t, acts);
            }
            if e.step_diff {
                step_diff_pane(ui, e, l, t);
            }
        }
    }
    if let Some((n, add)) = toggle {
        let first = e.columns.first().cloned();
        if add {
            if let Some(i) = e.columns.iter().position(|c| c == &n) {
                e.columns.remove(i);
            } else {
                e.columns.push(n);
            }
        } else if e.columns == [n.clone()] {
            e.columns.clear();
        } else {
            e.columns = vec![n];
        }
        if e.columns.first() != first.as_ref() {
            acts.push(Act::Reprofile);
        }
    }
}

/// Most bars a histogram draws (`query.profile` gives at most 20).
const MAX_BINS: usize = 20;
/// Height of the column profile's pane.
const PROFILE_H: f32 = 190.0;
/// Height of the step changes pane.
const DIFF_H: f32 = 150.0;
/// Width of a column's quality and distribution cells.
const CELL_W: f32 = 132.0;

/// A share as the editor shows it: whole percents, `<1%` for a few.
fn pct(x: f64, l: Lang) -> String {
    let n = (x * 100.0).round();
    let n = if x > 0.0 && n < 1.0 {
        "<1".to_string()
    } else {
        format!("{n:.0}")
    };
    crate::tr!(l, "{n}%", "{n} %", n)
}

/// Column quality under a column header: a bar of the valid, error and empty shares and the
/// three shares with their words (never the colour alone).
fn quality_cell(ui: &mut Ui, name: &str, c: Option<&ColumnProfile>, l: Lang, t: &Tokens) {
    ui.vertical(|ui| {
        ui.set_width(CELL_W);
        ui.spacing_mut().item_spacing.y = 0.0;
        let Some(c) = c else {
            ui.spinner();
            return;
        };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(CELL_W, 4.0), egui::Sense::hover());
        let p = ui.painter();
        let mut x = rect.min.x;
        for (share, col) in [(c.valid, t.ok), (c.error, t.err), (c.empty, t.text_faint)] {
            let w = (share as f32).clamp(0.0, 1.0) * rect.width();
            if w > 0.0 {
                p.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(x, rect.min.y), egui::vec2(w, rect.height())),
                    0.0,
                    col,
                );
            }
            x += w;
        }
        ui.add_space(2.0);
        let words = [
            (l.t("Valid", "Valide"), c.valid, t.ok),
            (l.t("Error", "Erreur"), c.error, t.err),
            (l.t("Empty", "Vide"), c.empty, t.text_faint),
        ];
        let summary: Vec<String> = words
            .iter()
            .map(|(w, x, _)| format!("{w} {}", pct(*x, l)))
            .collect();
        for (word, share, col) in words {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let (dot, _) = ui.allocate_exact_size(egui::vec2(7.0, 7.0), egui::Sense::hover());
                ui.painter().rect_filled(dot, 1.0, col);
                ui.label(
                    RichText::new(format!("{word} {}", pct(share, l)))
                        .small()
                        .color(t.text_dim),
                );
            });
        }
        let label = crate::tr!(
            l,
            "Quality of {name}: {summary}",
            "Qualité de {name} : {summary}",
            name,
            summary = summary.join(", ")
        );
        ui.allocate_response(egui::vec2(0.0, 0.0), egui::Sense::hover())
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    });
}

/// Column distribution under a column header: the most frequent values' bars and the distinct
/// and unique counts.
fn distribution_cell(ui: &mut Ui, name: &str, c: Option<&ColumnProfile>, l: Lang, t: &Tokens) {
    ui.vertical(|ui| {
        ui.set_width(CELL_W);
        ui.spacing_mut().item_spacing.y = 1.0;
        let Some(c) = c else {
            ui.spinner();
            return;
        };
        let (rect, _) = ui.allocate_exact_size(egui::vec2(CELL_W, 30.0), egui::Sense::hover());
        let p = ui.painter();
        let top = c.bars.iter().copied().max().unwrap_or(0).max(1);
        let n = c.bars.len().max(1);
        let bw = rect.width() / n as f32;
        for (i, k) in c.bars.iter().enumerate() {
            let h = (*k as f32 / top as f32) * rect.height();
            let x = rect.min.x + i as f32 * bw;
            p.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(x + bw * 0.1, rect.max.y - h.max(1.0)),
                    egui::pos2(x + bw * 0.9, rect.max.y),
                ),
                0.0,
                t.accent,
            );
        }
        let text = crate::tr!(
            l,
            "{distinct} distinct, {unique} unique",
            "{distinct} distinctes, {unique} uniques",
            distinct = c.distinct,
            unique = c.unique
        );
        let label = crate::tr!(
            l,
            "Distribution of {name}: {text}",
            "Distribution de {name} : {text}",
            name,
            text
        );
        ui.label(RichText::new(&text).small().color(t.text_dim))
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &label));
    });
}

/// The status line under the preview: what profiling reads, a click switching it.
fn profiling_status(ui: &mut Ui, e: &Editor, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    ui.horizontal(|ui| {
        let text = if e.full {
            l.t(
                "Column profiling based on the entire data set",
                "Profilage de colonne basé sur l'ensemble du jeu de données",
            )
        } else {
            l.t(
                "Column profiling based on top 1000 rows",
                "Profilage de colonne basé sur les 1000 premières lignes",
            )
        };
        let r = ui
            .add_enabled(
                !e.busy,
                egui::Button::new(RichText::new(text).small()).frame(false),
            )
            .why(!e.busy, busy_text(l))
            .on_hover_text(l.t(
                "Click to switch between the top 1000 rows and the entire data set",
                "Cliquez pour basculer entre les 1000 premières lignes et l'ensemble du jeu de données",
            ));
        if r.clicked() && !e.busy {
            acts.push(Act::Toggle(Toggle::Full));
        }
        match &e.profiled {
            None => {
                ui.spinner();
            }
            Some(Ok(p)) => {
                ui.label(
                    RichText::new(format!(
                        "· {}",
                        crate::trn!(
                            l,
                            p.rows,
                            ["{n} row profiled", "{n} rows profiled"],
                            ["{n} ligne profilée", "{n} lignes profilées"]
                        )
                    ))
                    .small()
                    .color(t.text_dim),
                );
            }
            Some(Err(err)) => {
                ui.label(
                    RichText::new(format!("⚠ {}", clip(err, 300)))
                        .small()
                        .color(t.warn),
                );
            }
        }
    });
}

/// The column profile's pane: the picked column's statistics and value distribution.
fn profile_pane(ui: &mut Ui, e: &Editor, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    ui.separator();
    let col = match &e.profiled {
        Some(Ok(p)) => p.column.clone(),
        _ => None,
    };
    let Some(col) = col else {
        ui.allocate_ui(egui::vec2(ui.available_width(), PROFILE_H), |ui| {
            let text = if e.columns.is_empty() {
                l.t(
                    "Click a column header to see its profile.",
                    "Cliquez sur un en-tête de colonne pour voir son profil.",
                )
            } else {
                l.t("Reading the profile…", "Lecture du profil…")
            };
            ui.label(RichText::new(text).color(t.text_dim));
        });
        return;
    };
    let name = s(&col, "name");
    let stats = col.get("statistics").cloned().unwrap_or(Value::Null);
    let histogram = col.get("histogram").filter(|h| h.is_object()).cloned();
    let rows: Vec<(&str, &str)> = vec![
        ("count", l.t("Count", "Nombre")),
        ("errors", l.t("Error", "Erreur")),
        ("empty", l.t("Empty", "Vide")),
        ("distinct", l.t("Distinct", "Distinct")),
        ("unique", l.t("Unique", "Unique")),
        ("empty_string", l.t("Empty string", "Texte vide")),
        ("min", l.t("Min", "Min")),
        ("max", l.t("Max", "Max")),
        ("average", l.t("Average", "Moyenne")),
        ("standard_deviation", l.t("Standard deviation", "Écart type")),
        ("zero", l.t("Zero", "Zéro")),
        ("even", l.t("Even", "Pair")),
        ("odd", l.t("Odd", "Impair")),
    ];
    ui.horizontal_top(|ui| {
        ui.set_height(PROFILE_H);
        ui.vertical(|ui| {
            ui.set_width(280.0);
            ui.label(
                RichText::new(format!(
                    "{} · {}",
                    l.t("Column statistics", "Statistiques de colonne"),
                    clip(&name, 40)
                ))
                .font(theme::bold(13.0)),
            );
            egui::ScrollArea::vertical()
                .id_salt("bicraft-pq-stats")
                .max_height(PROFILE_H - 24.0)
                .show(ui, |ui| {
                    egui::Grid::new("bicraft-pq-stats-grid")
                        .striped(true)
                        .spacing(egui::vec2(16.0, 2.0))
                        .show(ui, |ui| {
                            for (key, word) in rows {
                                let Some(v) = stats.get(key) else { continue };
                                ui.label(RichText::new(word).color(t.text_dim));
                                let shown = match v {
                                    Value::Number(n) => match n.as_f64() {
                                        Some(x) if x.fract() != 0.0 => l.decimals(
                                            format!("{x:.4}")
                                                .trim_end_matches('0')
                                                .trim_end_matches('.')
                                                .to_string(),
                                        ),
                                        Some(x) if x.abs() < 1e15 => format!("{x:.0}"),
                                        _ => l.decimals(n.to_string()),
                                    },
                                    other => cell(other, l),
                                };
                                ui.label(RichText::new(shown).color(t.text));
                                ui.end_row();
                            }
                        });
                });
        });
        rule(ui, t, PROFILE_H);
        ui.vertical(|ui| {
            if histogram.is_some() {
                ui.set_width((ui.available_width() * 0.45).max(200.0));
            }
            ui.label(
                RichText::new(l.t("Value distribution", "Distribution des valeurs")).font(theme::bold(13.0)),
            );
            let values: Vec<(String, u64)> = col
                .get("values")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(40)
                .map(|x| {
                    (
                        cell(x.get("value").unwrap_or(&Value::Null), l),
                        x.get("count").and_then(Value::as_u64).unwrap_or(0),
                    )
                })
                .collect();
            let top = values.iter().map(|v| v.1).max().unwrap_or(0).max(1);
            let w = (ui.available_width() - 200.0).max(80.0);
            egui::ScrollArea::vertical()
                .id_salt("bicraft-pq-values")
                .max_height(PROFILE_H - 24.0)
                .show(ui, |ui| {
                    for (v, k) in &values {
                        ui.horizontal(|ui| {
                            ui.allocate_ui(egui::vec2(140.0, 16.0), |ui| {
                                ui.set_width(140.0);
                                ui.add(egui::Label::new(RichText::new(clip(v, 24)).small()).truncate());
                            });
                            let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 12.0), egui::Sense::hover());
                            let bw = (*k as f32 / top as f32) * rect.width();
                            ui.painter().rect_filled(
                                egui::Rect::from_min_size(rect.min, egui::vec2(bw.max(1.0), rect.height())),
                                2.0,
                                t.accent,
                            );
                            ui.label(RichText::new(k.to_string()).small().color(t.text_dim));
                        });
                    }
                });
        });
        if let Some(h) = &histogram {
            rule(ui, t, PROFILE_H);
            ui.vertical(|ui| histogram_ui(ui, &name, h, e.busy, l, t, acts));
        }
    });
}

/// View › Step changes' pane (`query.step_diff`, G121): the step shown against the one before it.
fn step_diff_pane(ui: &mut Ui, e: &Editor, l: Lang, t: &Tokens) {
    ui.separator();
    let v = match &e.diffed {
        None => {
            ui.allocate_ui(egui::vec2(ui.available_width(), DIFF_H), |ui| {
                ui.label(
                    RichText::new(l.t(
                        "Comparing with the step before…",
                        "Comparaison avec l'étape précédente…",
                    ))
                    .color(t.text_dim),
                );
            });
            return;
        }
        Some(Err(err)) => {
            ui.allocate_ui(egui::vec2(ui.available_width(), DIFF_H), |ui| {
                ui.label(RichText::new(err.as_str()).color(t.text_dim));
            });
            return;
        }
        Some(Ok(v)) => v,
    };
    let n = |x: &Value, k: &str| x.get(k).and_then(Value::as_u64).unwrap_or(0);
    let list = |x: &Value, k: &str| x.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let rows = v.get("rows").cloned().unwrap_or(Value::Null);
    let cols = v.get("columns").cloned().unwrap_or(Value::Null);
    let removed = rows.get("removed").cloned().unwrap_or(Value::Null);
    let added = rows.get("added").cloned().unwrap_or(Value::Null);
    let changed = rows.get("changed").filter(|c| c.is_object()).cloned();
    let mut summary = match &changed {
        Some(c) => crate::tr!(
            l,
            "{cells} values changed in place, in {rows} rows",
            "{cells} valeurs modifiées sur place, dans {rows} lignes",
            cells = n(c, "cells"),
            rows = n(c, "rows")
        ),
        None => crate::tr!(
            l,
            "{count} rows removed, {count2} rows added",
            "{count} lignes supprimées, {count2} lignes ajoutées",
            count = n(&removed, "count"),
            count2 = n(&added, "count")
        ),
    };
    if rows.get("order_kept") == Some(&Value::Bool(false)) {
        summary.push_str(l.t(", order changed", ", ordre modifié"));
    }
    let names = |items: Vec<Value>, f: &dyn Fn(&Value) -> String| -> String {
        items.iter().take(8).map(f).collect::<Vec<_>>().join(", ")
    };
    let mut parts = Vec::new();
    let items = list(&cols, "added");
    if !items.is_empty() {
        parts.push(crate::tr!(
            l,
            "Columns added: {names}",
            "Colonnes ajoutées : {names}",
            names = names(items, &|c| s(c, "column"))
        ));
    }
    let items = list(&cols, "removed");
    if !items.is_empty() {
        parts.push(crate::tr!(
            l,
            "Columns removed: {names}",
            "Colonnes supprimées : {names}",
            names = names(items, &|c| s(c, "column"))
        ));
    }
    let items = list(&cols, "renamed");
    if !items.is_empty() {
        parts.push(crate::tr!(
            l,
            "Renamed: {names}",
            "Renommées : {names}",
            names = names(items, &|c| format!("{} → {}", s(c, "before"), s(c, "after")))
        ));
    }
    let items = list(&cols, "retyped");
    if !items.is_empty() {
        parts.push(crate::tr!(
            l,
            "Type changed: {names}",
            "Type modifié : {names}",
            names = names(items, &|c| format!(
                "{} ({} → {})",
                s(c, "column"),
                s(c, "before"),
                s(c, "after")
            ))
        ));
    }
    let columns = if parts.is_empty() {
        l.t("Columns unchanged", "Colonnes inchangées").to_string()
    } else {
        parts.join(" · ")
    };
    let row_text = |r: &Value| -> String {
        list(r, "values")
            .iter()
            .take(8)
            .map(|x| clip(&cell(x, l), 24))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    ui.allocate_ui(egui::vec2(ui.available_width(), DIFF_H), |ui| {
        ui.set_min_height(DIFF_H);
        ui.label(
            RichText::new(crate::tr!(
                l,
                "Step changes · {step} against {previous}",
                "Modifications de l'étape · {step} par rapport à {previous}",
                step = clip(&s(v, "step"), 40),
                previous = clip(&s(v, "previous"), 40)
            ))
            .font(theme::bold(13.0)),
        );
        let r = ui.label(RichText::new(&summary).color(t.text));
        crate::keyboard::live_region(ui.ctx(), r.id, &summary);
        ui.label(RichText::new(&columns).color(t.text));
        if let Some(note) = v.get("note").and_then(Value::as_str) {
            ui.label(RichText::new(format!("⚠ {note}")).small().color(t.warn));
        }
        egui::ScrollArea::vertical()
            .id_salt("bicraft-pq-step-diff")
            .max_height(DIFF_H - 70.0)
            .show(ui, |ui| match &changed {
                Some(c) => {
                    for x in list(c, "first") {
                        ui.label(
                            RichText::new(crate::tr!(
                                l,
                                "Row {row}, {column}: {before} → {after}",
                                "Ligne {row}, {column} : {before} → {after}",
                                row = n(&x, "row").saturating_add(1),
                                column = s(&x, "column"),
                                before = clip(&cell(x.get("before").unwrap_or(&Value::Null), l), 40),
                                after = clip(&cell(x.get("after").unwrap_or(&Value::Null), l), 40)
                            ))
                            .small()
                            .color(t.text_dim),
                        );
                    }
                }
                None => {
                    for (part, sign, word) in [
                        (&removed, "-", l.t("removed", "supprimée")),
                        (&added, "+", l.t("added", "ajoutée")),
                    ] {
                        for x in list(part, "first") {
                            ui.label(
                                RichText::new(format!("{sign} {word}: {}", row_text(&x)))
                                    .small()
                                    .color(t.text_dim),
                            );
                        }
                    }
                }
            });
    });
}

/// The literal of a histogram bound for a filter step of a `kind` histogram: numbers as they
/// are, dates and datetimes as `{date}` / `{datetime}`.
fn bound_literal(kind: &str, v: &Value) -> Value {
    match (kind, v.as_str()) {
        ("date", Some(d)) => json!({"date": d.get(..10).unwrap_or(d)}),
        ("datetime", Some(d)) if d.len() == 10 => json!({"datetime": format!("{d}T00:00:00")}),
        ("datetime", Some(d)) => json!({"datetime": d}),
        _ => v.clone(),
    }
}

/// The column profile's histogram (`query.profile` `histogram`, G122): a bar per value range,
/// each a button labelled with its range and count that filters the step to that range (one
/// Filter rows step, `>= from and < to`).
fn histogram_ui(ui: &mut Ui, column: &str, h: &Value, busy: bool, l: Lang, t: &Tokens, acts: &mut Vec<Act>) {
    let kind = s(h, "kind");
    let n = |k: &str| h.get(k).and_then(Value::as_u64).unwrap_or(0);
    ui.label(RichText::new(l.t("Histogram", "Histogramme")).font(theme::bold(13.0)));
    let bins: Vec<(Value, Value, u64)> = h
        .get("bins")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MAX_BINS)
        .map(|b| {
            (
                b.get("from").cloned().unwrap_or(Value::Null),
                b.get("to").cloned().unwrap_or(Value::Null),
                b.get("count").and_then(Value::as_u64).unwrap_or(0),
            )
        })
        .collect();
    let top = bins.iter().map(|b| b.2).max().unwrap_or(0).max(1);
    let count = bins.len().max(1);
    let height = PROFILE_H - 70.0;
    let bw = ((ui.available_width() - 8.0) / count as f32).clamp(6.0, 48.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (from, to, k) in &bins {
            let range = format!("{} – {}", cell(from, l), cell(to, l));
            let label = crate::trn!(
                l,
                k,
                [
                    "{range}: {n} row. Filter to this range",
                    "{range}: {n} rows. Filter to this range"
                ],
                [
                    "{range} : {n} ligne. Filtrer sur cette plage",
                    "{range} : {n} lignes. Filtrer sur cette plage"
                ],
                range
            );
            let (rect, r) = ui.allocate_exact_size(egui::vec2(bw - 2.0, height), egui::Sense::click());
            let fill = if r.hovered() || r.has_focus() {
                t.accent_hover
            } else {
                t.accent
            };
            let bh = (*k as f32 / top as f32) * rect.height();
            ui.painter().rect_filled(
                egui::Rect::from_min_max(egui::pos2(rect.min.x, rect.max.y - bh.max(1.0)), rect.max),
                0.0,
                fill,
            );
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !busy, &label));
            let r = r.on_hover_text(&label);
            if r.clicked() && !busy {
                let step = json!({"kind": "filter_rows", "column": column, "op": "greater_or_equal",
                    "value": bound_literal(&kind, from),
                    "and": {"op": "less", "value": bound_literal(&kind, to)}});
                acts.push(Act::Run(step));
            }
        }
    });
    let (lo, hi) = match (bins.first(), bins.last()) {
        (Some(a), Some(b)) => (cell(&a.0, l), cell(&b.1, l)),
        _ => (String::new(), String::new()),
    };
    ui.label(RichText::new(format!("{lo} – {hi}")).small().color(t.text_dim));
    ui.label(
        RichText::new(crate::tr!(
            l,
            "Binned {binned} · Null {nulls} · Error {errors}",
            "Répartis {binned} · Null {nulls} · Erreur {errors}",
            binned = n("binned"),
            nulls = n("nulls"),
            errors = n("errors")
        ))
        .small()
        .color(t.text_dim),
    );
}
