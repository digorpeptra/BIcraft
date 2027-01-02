//! The window, in DeckCraft's chrome (docs/dev/interface.md, "The look"): a title row, the command registry's tabs
//! over a ribbon card (`crate::ribbon`), the page on its canvas with the page tabs under it, a status bar.
//! Every click on the page goes through the renderer's hit map ([`bicraft_render::hits`]) to
//! the `view.interact` action the live viewer would send; the source runs it and sends the next
//! snapshot. The same code runs in every shell; what a shell cannot do ([`Caps`]) is not shown.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bicraft_env::timings;
use bicraft_render::hits::HitAction;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Sense, TextureHandle, TextureOptions, Vec2, pos2};
use serde_json::{Value, json};

use crate::actions::{self, Call};
use crate::backstage::{self, Backstage};
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::keyboard::Section;
use crate::logo::{self, Logo};
use crate::model_view::ModelView;
use crate::page_tabs::{self, PageTabs};
use crate::pages::{Key, Pages, Rendered};
use crate::prefs::{Prefs, Recent};
use crate::reading::Chrome;
use crate::shell::{Caps, Shell};
use crate::source::{Loaded, Notify, Origin, Request, Server, Update, Worker, WsFile};
use crate::theme::{self, Brightness, Tokens};
use crate::widgets;

/// Height of the title row (DeckCraft's `TITLE_H`).
pub const TITLE_H: f32 = 38.0;
/// Height of the status bar.
pub const STATUS_H: f32 = 28.0;
/// The time in which a second click is still of the double click that showed the folded ribbon, in seconds.
const UNFOLDED: f64 = 0.6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Report,
    /// The Data view (Desktop's table view, [`crate::data_view`]).
    Data,
    Model,
    /// The DAX query view ([`crate::dax_query`]).
    Query,
    /// The TMDL view ([`crate::tmdl_view`]).
    Tmdl,
    Validation,
}

impl Tab {
    /// The preference value (`report`, `model`, `validation`).
    pub fn name(self) -> &'static str {
        match self {
            Tab::Report => "report",
            Tab::Data => "data",
            Tab::Model => "model",
            Tab::Query => "query",
            Tab::Tmdl => "tmdl",
            Tab::Validation => "validation",
        }
    }

    pub fn from_name(s: &str) -> Tab {
        match s {
            "data" => Tab::Data,
            "model" => Tab::Model,
            "query" => Tab::Query,
            "tmdl" => Tab::Tmdl,
            "validation" => Tab::Validation,
            _ => Tab::Report,
        }
    }
}

/// The ribbon's tab: the registry's tabs (`crate::ribbon`); Report and Model show their view.
pub use crate::registry::Tab as RibbonTab;

/// A popup the viewer opens on a slicer (dropdown items, range inputs, relative date, text).
#[derive(Debug, Clone)]
pub struct Popup {
    pub spec: Value,
    pub at: Pos2,
    pub from: String,
    pub to: String,
    pub text: String,
    pub range: String,
    pub duration: String,
    pub period: String,
    /// Opened this frame: the click that opened it does not close it.
    pub fresh: bool,
    /// Opened from the keyboard (a dropdown slicer's Ctrl+Right, `crate::slicer_items`): its
    /// first item takes the focus, and Escape gives the focus back to the visual.
    pub keys: bool,
    /// The search typed in a dropdown slicer's list (`crate::slicer_dropdown`).
    pub search: String,
    /// The drawn search box that the list's own lies over, on screen (`in_place`): the reader types where they clicked.
    pub over: Option<Rect>,
}

impl Popup {
    pub(crate) fn new(spec: Value, at: Pos2) -> Popup {
        let s = |k: &str| match spec.get(k) {
            Some(Value::String(t)) => t.chars().take(10).collect(),
            Some(Value::Number(n)) => n.to_string(),
            _ => String::new(),
        };
        let (from, to) = (s("from"), s("to"));
        let text = spec.get("text").and_then(Value::as_str).unwrap_or("").to_string();
        let range = spec
            .get("range")
            .and_then(Value::as_str)
            .filter(|r| RANGES.contains(r))
            .unwrap_or("last")
            .to_string();
        let duration = spec
            .get("duration")
            .and_then(Value::as_f64)
            .filter(|d| d.is_finite() && *d >= 1.0)
            .map_or_else(|| "1".to_string(), |d| format!("{}", d.round() as i64));
        let period = spec
            .get("period")
            .and_then(Value::as_str)
            .filter(|p| PERIODS.contains(p))
            .unwrap_or("months")
            .to_string();
        Popup {
            spec,
            at,
            from,
            to,
            text,
            range,
            duration,
            period,
            fresh: true,
            keys: false,
            search: String::new(),
            over: None,
        }
    }

    /// The range typed, as the slicer takes it: an empty bound is none.
    pub(crate) fn range_action(&self) -> Value {
        let is_date = self.spec.get("is_date").and_then(Value::as_bool).unwrap_or(false);
        let read = |t: &str| -> Value {
            let t = t.trim();
            if t.is_empty() {
                Value::Null
            } else if is_date {
                Value::String(t.to_string())
            } else {
                t.replace(',', ".")
                    .parse::<f64>()
                    .ok()
                    .map_or(Value::String(t.to_string()), |x| json!(x))
            }
        };
        self.action(
            "slicer_range",
            json!({"from": read(&self.from), "to": read(&self.to)}),
        )
    }

    /// The relative date chosen.
    pub(crate) fn relative_action(&self) -> Value {
        let d = self
            .duration
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|d| d.is_finite())
            .map_or(1, |d| d.round().clamp(1.0, 1e6) as i64);
        self.action(
            "slicer_relative",
            json!({"range": self.range, "duration": d, "period": self.period}),
        )
    }

    /// The action `{action, page, visual, …extra}` of this popup's slicer.
    pub(crate) fn action(&self, action: &str, extra: Value) -> Value {
        let mut a = json!({"action": action, "page": self.spec["page"], "visual": self.spec["visual"]});
        if let (Some(o), Value::Object(e)) = (a.as_object_mut(), extra) {
            o.extend(e);
        }
        a
    }
}

/// The sides of today `slicer_relative` takes.
pub(crate) const RANGES: [&str; 3] = ["last", "next", "this"];

/// The relative-date periods `slicer_relative` takes (the viewer's list).
pub const PERIODS: [&str; 7] = [
    "days",
    "weeks",
    "calendar weeks",
    "months",
    "calendar months",
    "years",
    "calendar years",
];

/// File > Connect to server.
#[derive(Debug, Clone, Default)]
pub struct ConnectForm {
    pub url: String,
    pub workspace: String,
    pub token: String,
}

/// Where the page was drawn last: its screen rectangle and points per report pixel.
#[derive(Debug, Clone, Copy)]
pub struct Placed {
    pub rect: Rect,
    pub zoom: f32,
}

/// How the canvas scales the page: the page's `displayOption` (View › Page view) or the status
/// bar's zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewZoom {
    /// The whole page in the window (`FitToPage`, the default).
    FitPage,
    /// The page's width in the window, scrolled down (`FitToWidth`).
    FitWidth,
    /// One report pixel per point, scrolled (`ActualSize`).
    Actual,
    /// The zoom slider's percentage ([`ZOOM_MIN`] to [`ZOOM_MAX`]), scrolled.
    Percent(u16),
}

/// The zoom slider's range and step (percent).
pub const ZOOM_MIN: u16 = 10;
pub const ZOOM_MAX: u16 = 400;
pub const ZOOM_STEP: u16 = 10;
/// Largest side of the zoomed page on the screen (points): a larger zoom is held there.
const MAX_ZOOMED: f32 = 8000.0;

impl ViewZoom {
    /// The mode a page's `displayOption` names (`FitToPage` for anything else).
    pub fn of_page(display_option: Option<&str>) -> ViewZoom {
        match display_option {
            Some("FitToWidth") => ViewZoom::FitWidth,
            Some("ActualSize") => ViewZoom::Actual,
            _ => ViewZoom::FitPage,
        }
    }
}

/// What to do with a command's answer ([`App::run`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Then {
    /// Nothing more (an error goes to the error bar).
    Nothing,
    /// Keep it as the Info page's `file.inspect`.
    Inspect,
    /// The other program's changes brought in, or not ([`crate::other_program::answer`]).
    Outside { over: bool },
    /// Keep it as the output of a Backstage Export task (its id).
    Output(&'static str),
    /// As [`Then::Output`], then the shell's download of the workspace file written (the
    /// browser's exports, [`crate::shell::Shell::download`]).
    Download(&'static str, String),
    /// As [`Then::Output`], then the shell's print of the workspace PDF written (the browser's
    /// Print, [`crate::shell::Shell::print`]).
    Print(&'static str, String),
    /// The page spec of Duplicate's first step: apply it as a new page.
    Duplicate { key: String, name: String },
    /// Show the page the command created (`page.add`).
    ShowPage,
    /// Show the answer of a read command run from a button (its id).
    Show(&'static str),
    /// The answer of the open parameters form ([`crate::form`]).
    Form,
    /// The names a picker of the open form asked for ([`crate::form::looked_up`]).
    Lookup(crate::registry::Obj),
    /// What the map of the Add a map type form can be matched by (`map_keys.rs`).
    MapKeys,
    /// The answer of a `recovery.*` command or an automatic save ([`crate::recovery::answer`]).
    Recovery(&'static str),
    /// The values of a column for the Filters pane (field text, the snapshot revision asked at).
    FilterValues(String, u64),
    /// Select the visual a command created (`visual.add`: its `page` and `visual`).
    SelectVisual,
    /// The server's answer to a frame's Export to PDF or Print ([`crate::reading::frame_exported`]).
    FrameExport,
    /// The server's answer to an owner's embed tokens call ([`crate::embed_tokens::answer`]).
    Embed(crate::embed_tokens::Step),
    /// The answer of one of the formula bar's commands ([`crate::formula::answer`]).
    Formula(crate::formula::Step),
    /// `visual.copy`'s clip: to the clipboards ([`crate::canvas::copied`]).
    Clipboard,
    /// Select what `visual.paste` or `visual.duplicate` made ([`crate::canvas::pasted`]).
    SelectPasted,
    /// What the fields chosen for visuals changed is said ([`crate::fields_dialog::replaced`]).
    FieldsReplaced,
    /// The answer of one of the Data view's commands ([`crate::data_view::answer`]).
    Data(crate::data_view::Step),
    /// A window of a table's rows past the snapshot's ([`crate::visual_rows::answer`]).
    Rows(crate::visual_rows::Step),
    /// The page's first figure under what a phone's sheet has staged ([`crate::phone_filters::foretold`]).
    PhoneFigure(u64),
    /// The values a search in that sheet looks for ([`crate::phone_filters::search`]).
    PhoneValues(crate::phone_choices::Of, String),
    /// Rows a copy of selected cells reads ([`crate::cell_select::answer`]).
    CopyCells(crate::cell_select::Fetch),
    /// The answer of a Get data, Navigator or Enter data command ([`crate::get_data::answer`]).
    GetData(crate::get_data::Step),
    /// The answer of a Data source settings command ([`crate::source_settings::answer`]).
    SourceSettings(crate::source_settings::Step),
    /// The answer of `view.kept`, for the Options dialog ([`crate::kept_page::answer`]).
    Kept,
    /// The answer of one of the Power Query editor's commands ([`crate::pq_editor::answer`]).
    Pq(crate::pq_editor::Step),
    /// The answer of a rich content command (`crate::rich`: insert, edit, format).
    Rich(crate::rich::Step),
    /// The selected visual's own formatting for the Format visual tab
    /// ([`crate::format_pane::props_answer`]), read at that snapshot revision.
    FormatProps {
        page: String,
        visual: String,
        revision: u64,
    },
    /// The answer of an edit of the Format visual tab ([`crate::format_pane::edit_answer`]).
    FormatEdit { page: String, visual: String },
    /// The answer of the Format pane's Size and position card ([`crate::size_card::answer`]).
    SizeMove,
    /// The values of the column the Data colours card lists colours for
    /// ([`crate::format_pane::values_answer`]): its field text, the revision asked at.
    FormatValues { field: String, revision: u64 },
    /// The answer of a Performance analyzer command ([`crate::perf_pane::answer`]).
    Perf(&'static str),
    /// A Problems pane analysis asked at (snapshot revision, best practices)
    /// ([`crate::problems_pane::answer`]).
    Problems(u64, bool, crate::problems_pane::Check),
    /// The answer of the visual calculations window's Apply ([`crate::viscalc_dialog::answer`]).
    VisualCalc,
    /// The visual calculations window's live preview of the name and expression in its key
    /// ([`crate::viscalc_dialog::preview_answer`]).
    VisualCalcPreview(String),
    /// The answer of Autodetect relationships ([`crate::autodetect::answer`]).
    Autodetect,
    /// The answers of Edit parameters' list and OK ([`crate::param_edit::answer`]).
    ParamEdit,
    /// About's diagnostics, to the clipboard ([`crate::backstage::diagnostics_answer`]).
    Diagnostics,
    /// The answer of New date table ([`crate::date_table_dialog::answer`]).
    DateTable,
    /// The databases of the Model view's cards, for this revision of the model (`sources.list`).
    Databases(u64),
    /// The sources of a report whose refresh was refused its files ([`crate::file_access::answer`]).
    FileAccess,
    /// The setting of a workspace whose result was too large ([`crate::large_results::answer`]).
    LargeResults,
    /// The same, for the dialog of the project's data ([`crate::data_age::answer`]).
    DataFolder,
    /// The rows of tables just loaded, and what their load said ([`crate::data_load::answer`]).
    Loaded(String),
    /// The answers of Mark as date table ([`crate::mark_date_dialog::answer`]).
    MarkDate(crate::mark_date_dialog::Step),
    /// The answer of Manage aggregations' Apply all ([`crate::aggs_dialog::answer`]).
    Aggs,
    /// The answer of Insert › Icons ([`crate::icon_gallery::answer`]).
    Icon,
    /// The answer of Icons of the values ([`crate::value_icons_ui::answer`]).
    ValueIcons,
    /// The answers of Manage relationships and its Create / Edit window
    /// ([`crate::relationships_dialog::answer`]).
    Rels(crate::relationships_dialog::Step),
    /// The answers of Manage security roles' Check and Save ([`crate::roles_dialog::answer`]).
    Roles(crate::roles_dialog::Step),
    /// The values of the column the Groups dialog groups ([`crate::group_dialog::values_answer`]).
    GroupValues,
    /// The measure the Quick measures dialog made ([`crate::quick_dialog::made`]).
    QuickMade,
    /// The values of the Quick measures dialog's filter column ([`crate::quick_dialog::values_answer`]).
    QuickValues(String),
    /// How many moments a date column of an axis has ([`crate::date_axis::answer`]).
    Moments(String, String),
    /// The answer of the DAX query view's Run or Update model ([`crate::dax_query::answer`]).
    DaxQuery(crate::dax_query::Step),
    /// The answer of the TMDL view's Script or Apply ([`crate::tmdl_view::answer`]).
    Tmdl(crate::tmdl_view::Step),
    /// The answer of Find and replace in DAX or New measures from a template
    /// ([`crate::bulk_dialog::answer`]).
    Bulk(crate::bulk_dialog::Step),
    /// The answer of Import translations' Preview or Apply ([`crate::translations_dialog::answer`]).
    Translations(crate::translations_dialog::Step),
    /// The answers of the Macros window ([`crate::macros_dialog::answer`]).
    Macros(crate::macros_dialog::Step),
    /// The answers of the Value styles dialog ([`crate::value_styles_dialog::answer`]).
    ValueStyles(crate::value_styles_dialog::Step),
}

/// A question asked before an action that cannot be undone from the window.
#[derive(Debug, Clone, PartialEq)]
pub enum Confirm {
    DeletePage {
        name: String,
        label: String,
    },
    /// Close the document at this index although it has unsaved edits.
    CloseDoc(usize),
    /// Replace the open document, which has unsaved edits, with report template `id` (`name`
    /// is its name; [`crate::template_gallery`]).
    Template {
        id: String,
        name: String,
    },
    /// Raise the model's compatibility level to apply the TMDL script `script` of tab `tab`
    /// ([`crate::tmdl_view`]).
    TmdlUpgrade {
        tab: u64,
        script: String,
        from: u64,
        to: u64,
        /// What needs it, as the script names it.
        objects: Vec<String>,
    },
}

/// What the window keeps of one open document: its source and what it shows. The active
/// document's lives in [`App`]'s own fields (so every view reads `app.loaded`…); the others wait
/// here, their sources still running, and swap in when their tab is picked.
#[derive(Default)]
pub struct Doc {
    origin: Option<Origin>,
    worker: Option<Worker>,
    pending: Option<Origin>,
    loaded: Option<Loaded>,
    error: Option<String>,
    offline: Offline,
    status: String,
    status_seen: Option<(String, f64, Option<u64>)>,
    access: Option<String>,
    shown: Option<Rendered>,
    texture: Option<(Key, TextureHandle)>,
    placed: Option<Placed>,
    popup: Option<Popup>,
    model_view: ModelView,
    last_action: Option<Value>,
    answers: u64,
    calls: Vec<(u64, &'static str, Then)>,
    info: Option<Result<Value, String>>,
    info_rev: Option<u64>,
    output: Option<(&'static str, Option<Result<Value, String>>)>,
    files: Option<Result<Vec<WsFile>, String>>,
    cmd: crate::ribbon::DocUi,
    refused: bool,
    ended: bool,
    failed: Option<(&'static str, String)>,
    outside: Option<crate::other_program::Ask>,
    autosave: crate::recovery::Clock,
    formula: crate::formula::FormulaBar,
    filters: crate::filters_pane::FiltersUi,
    selection: crate::selection_pane::SelectionUi,
    format: crate::format_pane::FormatUi,
    bookmarks: crate::bookmarks_pane::BookmarksUi,
    sync: crate::sync_pane::SyncUi,
    scroll: crate::pages::Scrolls,
    gantt: crate::pages::GanttViews,
    rows: crate::visual_rows::Rows,
    cells: Option<crate::cell_select::CellSel>,
    words: crate::outline::Places,
    drill_role: std::collections::HashMap<String, String>,
}

impl Doc {
    /// The tab's label (the file name) and whether it has unsaved edits.
    fn tab_label(&self) -> (String, bool) {
        doc_label(self.origin.as_ref(), self.loaded.as_ref())
    }
}

/// A document's file name and its unsaved state, from its snapshot (else its origin).
fn doc_label(origin: Option<&Origin>, loaded: Option<&Loaded>) -> (String, bool) {
    let path = loaded
        .and_then(|l| l.snap.pointer("/source/path").and_then(Value::as_str))
        .unwrap_or("");
    let base = path.rsplit(['/', '\\']).next().unwrap_or("");
    let name = if base.is_empty() {
        origin.map(Origin::label).unwrap_or_else(|| "BIcraft".into())
    } else {
        base.to_string()
    };
    let dirty = loaded.is_some_and(|l| {
        ["model", "report", "queries"]
            .iter()
            .any(|k| l.snap.pointer(&format!("/dirty/{k}")).and_then(Value::as_bool) == Some(true))
    });
    (name, dirty)
}

/// Whether a document's source is out of reach, and when it asks its server again.
#[derive(Debug, Default)]
struct Offline {
    on: bool,
    /// The wait the source announced ([`Update::Offline`]), not counted from yet.
    wait_ms: Option<u64>,
    /// When the wait ends (egui's time).
    until: Option<f64>,
    /// What it said of its failure ([`Update::Error`]).
    said: Option<String>,
}

impl Offline {
    /// Whether the source said that it asks again.
    fn counts(&self) -> bool {
        self.until.is_some() || self.wait_ms.is_some()
    }

    /// The whole seconds left before the source asks again, at time `now`; `None` once it does.
    fn left(&mut self, now: f64) -> Option<u64> {
        if let Some(ms) = self.wait_ms.take() {
            self.until = Some(now + ms as f64 / 1000.0);
        }
        let left = self.until? - now;
        (left > 0.0).then(|| left.ceil() as u64)
    }
}

/// Height of the document tab strip.
pub const DOC_TABS_H: f32 = 30.0;
/// Most commands kept in [`App::sent`].
const MAX_SENT: usize = 500;

/// How many of the window's frames `BICRAFT_TIMINGS` tells ([`bicraft_env::timings`]): the first
/// 12, or `BICRAFT_TIMINGS_FRAMES` (a run of hours followed frame by frame).
fn timed_frames() -> u32 {
    static FRAMES: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *FRAMES.get_or_init(|| {
        bicraft_env::var("BICRAFT_TIMINGS_FRAMES")
            .ok()
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or(12)
    })
}

pub struct App {
    pub lang: Lang,
    /// The platform egui reports (the browser's on the web), read each frame: the key names of
    /// messages written away from a frame ([`crate::chord_label`]).
    pub os: egui::os::OperatingSystem,
    /// The session's UI language for the text inside visuals (`--lang`).
    pub ui_tag: String,
    /// The system's language, or the one the shell was asked for ([`Shell::lang_given`]).
    pub system_tag: String,
    pub origin: Option<Origin>,
    worker: Option<Worker>,
    pending: Option<Origin>,
    pub loaded: Option<Loaded>,
    pub error: Option<String>,
    pub status: String,
    /// The status message seen last, when it came and the document's revision then
    /// ([`App::age_status`]).
    status_seen: Option<(String, f64, Option<u64>)>,
    /// A status message that the focused control says by its own state: shown, not said again.
    pub said_by_focus: Option<String>,
    /// Text to put on the clipboard at the next frame ([`crate::backstage::diagnostics_answer`]).
    pub copy_out: Option<String>,
    /// A server's answer: `reader`, `editor` or `owner`.
    pub access: Option<String>,
    /// The command the status bar tells about, for its few seconds.
    said: crate::action_words::Said,
    /// The settings kept the Validation view: the first document opens the Problems pane.
    problems_wanted: bool,
    /// The answer of [`Shell::sign_out`] while it runs.
    signing_out: Option<crate::shell::SignOutSlot>,
    /// The answer of [`Shell::open_in_desktop`] while it runs.
    pub(crate) opening: Option<crate::shell::OpenSlot>,
    /// The commands sent and not answered yet: (tag, id, what to do with the answer).
    calls: Vec<(u64, &'static str, Then)>,
    /// The answers of what ran without a document ([`App::runs_alone`]), taken in at the next frame.
    alone: Vec<Update>,
    /// The Info page's `file.inspect` and the revision it was read at.
    pub info: Option<Result<Value, String>>,
    info_rev: Option<u64>,
    /// The last Export task's output (`None` inside: still running).
    pub output: Option<(&'static str, Option<Result<Value, String>>)>,
    /// The server workspace's files (Open > Browse).
    pub files: Option<Result<Vec<WsFile>, String>>,
    /// The server refused the active document's source (its tab closes, [`App::strip_note`]
    /// says why).
    refused: bool,
    /// The caller's access to the active document ended ([`Update::Ended`]): the window shows
    /// only that ([`crate::reading::ended_view`]).
    pub ended: bool,
    /// The last command that failed and what [`App::error`] said of it.
    pub(crate) failed: Option<(&'static str, String)>,
    /// What the window asks about the file another program changed ([`crate::other_program`]).
    pub(crate) outside: Option<crate::other_program::Ask>,
    /// The active document's source failed and has sent nothing since ([`Update::Error`]); a
    /// refused command is not one of its failures.
    offline: Offline,
    /// A message of the document tab strip: why a tab could not open (the server's limit or
    /// 503 answer). Cleared by a click on it.
    pub strip_note: Option<String>,
    /// The other open documents; `docs[active]` is an empty stand-in for the active one, whose
    /// state is in the fields above.
    docs: Vec<Doc>,
    active: usize,
    /// Frames begun, up to [`timed_frames`], and the page drawing last told, for
    /// [`bicraft_env::timings`].
    frames: u32,
    timed_page: Option<Key>,
    /// Snapshot and command counters shared by every document (render-cache keys, answer tags).
    seq: u64,
    tag: u64,
    /// Every command sent, oldest first (at most 500; tests and the status bar).
    pub sent: Vec<Call>,
    /// The File view, when it is open.
    pub backstage: Option<Backstage>,
    /// Set by a Backstage action that returns to the document.
    pub(crate) close_backstage_now: bool,
    /// The page tabs' state (renaming, dragging).
    pub page_tabs: PageTabs,
    /// How much of the window shows around the report: the whole app, the viewer or the report
    /// alone ([`crate::reading`]); pure view state.
    pub chrome: crate::reading::Chrome,
    /// The page the app URL named (`page=`), shown once the report is there
    /// ([`crate::reading::apply_start_page`]).
    pub start_page: Option<String>,
    /// The pages that turn by themselves ([`crate::play`]).
    pub play: crate::play::Play,
    /// A confirmation being asked.
    pub confirm: Option<Confirm>,
    pub tab: Tab,
    /// The ribbon's tab.
    pub ribbon_tab: RibbonTab,
    /// The active document's command state: the visual selected, a read command's answer.
    pub cmd: crate::ribbon::DocUi,
    /// The parameters form being filled ([`crate::form::open`]).
    pub form: Option<crate::form::Form>,
    /// The command palette, when it is open (Ctrl+Shift+P, [`crate::palette`]).
    pub palette: Option<crate::palette::Palette>,
    /// The Report view's Build and Data panes' view state ([`crate::panes`]).
    pub panes: crate::panes::PanesUi,
    /// The Filters pane's view state.
    pub filters: crate::filters_pane::FiltersUi,
    /// The Selection pane's view state ([`crate::selection_pane`]).
    pub selection: crate::selection_pane::SelectionUi,
    /// The Bookmarks pane's view state ([`crate::bookmarks_pane`]).
    pub bookmarks: crate::bookmarks_pane::BookmarksUi,
    /// The Sync slicers pane's view state ([`crate::sync_pane`]).
    pub sync: crate::sync_pane::SyncUi,
    pub prefs: Prefs,
    /// The shell's services.
    pub shell: Shell,
    pub(crate) fonts: bool,
    pub(crate) pages: Option<Pages>,
    /// The snapshots and the visuals' rows received, freed off the window's thread.
    pub(crate) kept: crate::discard::Kept,
    sync_render: bool,
    pub(crate) texture: Option<(Key, TextureHandle)>,
    /// The page on screen (rendered image and hit map).
    pub shown: Option<Rendered>,
    /// Where the report in words was read on to ([`crate::outline`]).
    pub words: crate::outline::Places,
    pub placed: Option<Placed>,
    /// What the pointer went down on, until the frame after its release ([`crate::press`]).
    /// The part in sight of a page brought far nearer.
    pub(crate) near: crate::near_part::Near,
    pub(crate) press: Option<crate::press::Press>,
    /// The last frame showed the drawing of something else than the page wanted ([`App::shows_other`]).
    pub(crate) stands_in: bool,
    /// Where the reader's pointer is over a button, shape or navigator button (hovered or
    /// pressed): the page is drawn with it in that state (`bicraft_render::states`).
    pub pointer: Option<bicraft_render::states::Pointer>,
    /// The reader's view of each Gantt, by visual name: the lines scrolled and the time line's
    /// zoom (view state, never in the file; [`crate::gantt_ui`]).
    pub gantt: crate::pages::GanttViews,
    /// The first item (a grid's row or column, a multi-row card's card, a chart's category) the
    /// reader scrolled each visual to, by visual name (view state, never in the file;
    /// [`crate::visual_scroll`]).
    pub scroll: crate::pages::Scrolls,
    /// The rows of the page's tables read past the snapshot's, as the reader scrolls them (view
    /// state; [`crate::visual_rows`]).
    pub rows: crate::visual_rows::Rows,
    /// The status bar's zoom (fit page, fit width, actual size, a percentage): a view setting
    /// of this window over the page's View › Page view; `None` follows the page.
    pub view_zoom: Option<ViewZoom>,
    /// The window as narrow as a phone, and what fingers do to the page ([`crate::phone`]).
    pub phone: crate::phone::PhoneUi,
    pub popup: Option<Popup>,
    /// The Model tab's diagram (zoom, pan, selection).
    pub model_view: ModelView,
    pub connect: Option<ConnectForm>,
    title: String,
    /// The last action sent and the answers received (tests, status bar).
    pub last_action: Option<Value>,
    pub answers: u64,
    /// The theme applied to egui's style.
    pub(crate) applied: Option<Brightness>,
    /// The logo shown on the window, and the size its icon was given at.
    pub(crate) applied_logo: Option<(Logo, u32)>,
    /// The UI control channel's requests and waits (opt-in, [`crate::control`]).
    pub control: crate::control::Control,
    /// The last command answers (tag, result), newest last (the control channel's replies).
    pub(crate) answered: Vec<(u64, Result<Value, String>)>,
    /// Auto-recovery and autosave ([`crate::recovery`]).
    /// The DAX formula bar ([`crate::formula`]).
    pub formula: crate::formula::FormulaBar,
    pub recovery: crate::recovery::RecoveryUi,
    /// The active document's autosave clock ([`crate::recovery::tick`]).
    pub(crate) autosave: crate::recovery::Clock,
    /// The reader's drill on the canvas: header icons, menus, tooltip pages ([`crate::drill`]).
    pub drill: crate::drill::DrillUi,
    /// The cells selected on a table or matrix of the canvas (view state; [`crate::cell_select`]).
    pub cells: Option<crate::cell_select::CellSel>,
    /// The values of the page's visuals a screen reader reads ([`crate::visual_table`]).
    pub(crate) visual_values: crate::visual_table::Values,
    /// Canvas editing: the drag in progress and the in-app clipboard, shared by the documents
    /// ([`crate::canvas`]).
    pub canvas: crate::canvas::CanvasUi,
    /// The zones of a visual laid out by hand ([`crate::zones_ui`]).
    pub zones: crate::zones_ui::ZonesUi,
    /// The page drawn in focus mode ([`crate::focus`]), built once per snapshot.
    pub(crate) focus_view: crate::focus::FocusCache,
    /// View › Mobile layout and the phone canvas drawn ([`crate::mobile`]).
    pub mobile: crate::mobile::MobileUi,
    /// Keyboard navigation: the sections Ctrl+F6 cycles, the dialogs' focus, the focus ring
    /// ([`crate::keyboard`]).
    pub keyboard: crate::keyboard::KeyboardUi,
    /// The theme and report contrast the system's high contrast replaced while the app runs
    /// ([`App::system_contrast_changed`]): restored when it goes off, and what the preferences
    /// keep meanwhile.
    pub(crate) before_system_contrast: Option<(Brightness, bool)>,
    /// The faces found for the characters the bundled ones lack ([`crate::faces`]).
    pub(crate) faces: crate::faces::Faces,
    /// The language whose words the server could not give, once said ([`crate::parts`]).
    pub(crate) wordless: Option<Lang>,
    /// Whether the message that the server could not give a face for Calibri has been shown.
    pub(crate) faceless: bool,
    /// The shell dialog the window waits on ([`crate::dialogs`]).
    pub(crate) asked: std::cell::RefCell<Option<crate::dialogs::Asked>>,
    /// The path asked for by hand, where the system has no dialog.
    pub(crate) typed_path: std::cell::RefCell<Option<crate::typed_path::Typed>>,
    /// The keyboard's order of the page's visuals ([`crate::visual_focus::order`]).
    pub(crate) stops: std::cell::RefCell<crate::visual_focus::KeptOrder>,
    /// The data points of the page's visuals ([`crate::point_keys::targets`]).
    pub(crate) points: std::cell::RefCell<crate::point_keys::KeptTargets>,
    /// New project's name and template while its folder dialog is up.
    new_project_folder: Option<(String, Option<PathBuf>)>,
}

/// How long a status message stays when nothing else happens, in seconds.
const LONGEST_STATUS_SECS: f64 = 30.0;

impl App {
    /// A window in language `lang_tag` (also the session's UI language) in `shell`, or in the
    /// language the settings keep.
    pub fn new(lang_tag: &str, shell: Shell) -> App {
        let stored = shell.prefs.as_ref().map(|s| s.load());
        let mut prefs = stored.as_ref().map(Prefs::from_json).unwrap_or_default();
        // the operating system's high contrast, until the user picks a theme
        if shell.system_high_contrast && stored.as_ref().and_then(|v| v.get("theme")).is_none() {
            prefs.theme = Brightness::HighContrast;
            prefs.report_contrast = true;
        }
        let tag = match prefs.language.as_str() {
            kept if !shell.lang_given && Lang::find(kept).is_some() => kept.to_string(),
            _ => lang_tag.to_string(),
        };
        if let Some(tell) = &shell.tell_language {
            tell(&tag);
        }
        let faces = crate::faces::Faces::new(&shell);
        // the Validation view is gone: a window that was left on it opens the Problems pane
        let problems_wanted = Tab::from_name(&prefs.tab) == Tab::Validation;
        if problems_wanted {
            prefs.tab = Tab::Report.name().to_string();
        }
        App {
            failed: None,
            outside: None,
            lang: Lang::from_tag(&tag),
            os: egui::os::OperatingSystem::from_target_os(),
            ui_tag: tag,
            system_tag: lang_tag.to_string(),
            origin: None,
            worker: None,
            pending: None,
            loaded: None,
            error: None,
            status: String::new(),
            status_seen: None,
            said_by_focus: None,
            copy_out: None,
            access: None,
            said: Default::default(),
            problems_wanted,
            signing_out: None,
            opening: None,
            calls: Vec::new(),
            alone: Vec::new(),
            info: None,
            info_rev: None,
            output: None,
            files: None,
            refused: false,
            ended: false,
            offline: Offline::default(),
            strip_note: None,
            docs: Vec::new(),
            active: 0,
            frames: 0,
            timed_page: None,
            seq: 0,
            tag: 0,
            sent: Vec::new(),
            backstage: None,
            close_backstage_now: false,
            page_tabs: PageTabs::default(),
            chrome: crate::reading::Chrome::Full,
            start_page: None,
            play: Default::default(),
            confirm: None,
            tab: Tab::from_name(&prefs.tab),
            ribbon_tab: crate::ribbon::tab_of(Tab::from_name(&prefs.tab)),
            cmd: crate::ribbon::DocUi::default(),
            form: None,
            palette: None,
            panes: crate::panes::PanesUi::default(),
            filters: crate::filters_pane::FiltersUi::default(),
            selection: crate::selection_pane::SelectionUi::default(),
            bookmarks: crate::bookmarks_pane::BookmarksUi::default(),
            sync: crate::sync_pane::SyncUi::default(),
            prefs,
            shell,
            fonts: false,
            pages: None,
            kept: crate::discard::Kept::default(),
            sync_render: false,
            texture: None,
            shown: None,
            words: Default::default(),
            placed: None,
            near: crate::near_part::Near::default(),
            press: None,
            stands_in: false,
            pointer: None,
            gantt: crate::pages::GanttViews::new(),
            scroll: crate::pages::Scrolls::new(),
            rows: crate::visual_rows::Rows::default(),
            view_zoom: None,
            phone: Default::default(),
            popup: None,
            model_view: ModelView::default(),
            connect: None,
            title: String::new(),
            last_action: None,
            answers: 0,
            applied: None,
            applied_logo: None,
            control: crate::control::Control::default(),
            answered: Vec::new(),
            recovery: crate::recovery::RecoveryUi::default(),
            autosave: crate::recovery::Clock::default(),
            formula: crate::formula::FormulaBar::default(),
            drill: crate::drill::DrillUi::default(),
            cells: None,
            visual_values: Default::default(),
            canvas: crate::canvas::CanvasUi::default(),
            zones: crate::zones_ui::ZonesUi::default(),
            focus_view: crate::focus::FocusCache::default(),
            mobile: crate::mobile::MobileUi::default(),
            keyboard: crate::keyboard::KeyboardUi::default(),
            before_system_contrast: None,
            faces,
            wordless: None,
            faceless: false,
            asked: std::cell::RefCell::new(None),
            typed_path: std::cell::RefCell::new(None),
            stops: std::cell::RefCell::default(),
            points: std::cell::RefCell::default(),
            new_project_folder: None,
        }
    }

    /// Renders pages on the window's thread with the bundled fonts only (tests: deterministic,
    /// the same on every machine).
    pub fn with_sync_render(mut self) -> App {
        self.sync_render = true;
        self
    }

    /// Whether pages render on the window's thread (tests: no waiting).
    pub fn sync_rendering(&self) -> bool {
        self.sync_render
    }

    /// Opens a file or project (the worker starts on the next frame).
    pub fn open_path(&mut self, path: &Path) {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if crate::get_data::opened(self, &path) {
            return;
        }
        let now = self.now();
        self.prefs.add_recent(&path, now);
        self.save_prefs();
        self.open_origin(Origin::Local {
            path,
            lang: self.ui_tag.clone(),
        });
    }

    /// Connects to a server.
    pub fn open_server(&mut self, server: Server) {
        self.prefs.add_server(&server.url, &server.workspace);
        self.save_prefs();
        self.open_origin(Origin::Remote(server));
    }

    /// The clock of the shell (seconds since 1970; 0 without one).
    pub fn now(&self) -> u64 {
        self.shell.now.as_ref().map_or(0, |f| f())
    }

    /// The reader's today, as a serial day in the local time zone (a Gantt's today line); `None`
    /// without a clock.
    pub fn today_serial(&self) -> Option<i64> {
        let secs = i64::try_from(self.now()).ok().filter(|s| *s > 0)?;
        let offset = self
            .shell
            .local_offset
            .as_ref()
            .and_then(|f| f(secs.saturating_mul(1000)))
            .unwrap_or(0);
        let local = secs.checked_add(i64::from(offset).checked_mul(60)?)?;
        local
            .div_euclid(86_400)
            .checked_sub(bicraft_locale::calendar::SERIAL_EPOCH)
    }

    // --- documents ------------------------------------------------------------------------

    /// Opens `o` in a new document tab (the worker starts on the next frame): its tab if it is
    /// already open; the current document when the shell keeps one only (the browser); refused
    /// with a message beyond [`Shell::max_docs`].
    pub fn open_origin(&mut self, o: Origin) {
        self.backstage = None;
        self.close_backstage_now = true;
        if self.origin.as_ref() == Some(&o) && self.pending.is_none() {
            return;
        }
        if let Some(i) = self
            .docs
            .iter()
            .position(|d| d.origin.as_ref() == Some(&o) || d.pending.as_ref() == Some(&o))
        {
            self.switch_doc(i);
            return;
        }
        if self.docs.is_empty() {
            self.docs.push(Doc::default());
            self.active = 0;
        }
        let empty = self.origin.is_none() && self.pending.is_none();
        let max = self.shell.max_docs.max(1);
        if empty || max == 1 {
            self.pending = Some(o);
            return;
        }
        if self.docs.len() >= max {
            self.error = Some(crate::tr!(
                self.lang,
                "At most {max} files open at once: close one first.",
                "{max} fichiers ouverts au plus : fermez-en un d'abord.",
                max
            ));
            return;
        }
        let cur = self.take_doc();
        if let Some(slot) = self.docs.get_mut(self.active) {
            *slot = cur;
        }
        self.docs.push(Doc::default());
        self.active = self.docs.len().saturating_sub(1);
        self.pending = Some(o);
    }

    /// The open documents' tab labels and unsaved states, in tab order, and the active one.
    pub fn doc_tabs(&self) -> (Vec<(String, bool)>, usize) {
        let tabs = self
            .docs
            .iter()
            .enumerate()
            .map(|(i, d)| {
                if i == self.active {
                    doc_label(
                        self.origin.as_ref().or(self.pending.as_ref()),
                        self.loaded.as_ref(),
                    )
                } else {
                    d.tab_label()
                }
            })
            .collect();
        (tabs, self.active)
    }

    /// The document tab of server workspace file `file` (the browser's document tabs: a
    /// document view each), open or opening.
    pub fn workspace_doc(&self, file: &str) -> Option<usize> {
        let is = |o: Option<&Origin>| matches!(o, Some(Origin::Workspace { file: f, .. }) if f == file);
        (0..self.docs.len()).find(|&i| {
            if i == self.active {
                is(self.origin.as_ref()) || is(self.pending.as_ref())
            } else {
                self.docs
                    .get(i)
                    .is_some_and(|d| is(d.origin.as_ref()) || is(d.pending.as_ref()))
            }
        })
    }

    /// The index of the active document.
    pub fn active_doc(&self) -> usize {
        self.active
    }

    /// Whether the window acts as a reader's: a server's reader, or any caller in a reading view
    /// ([`crate::reading`]); every command that changes the report is then refused, as for a
    /// reader.
    pub fn reads_only(&self) -> bool {
        self.access.as_deref() == Some("reader") || self.chrome.reading()
    }

    /// A document is open (or opening).
    pub fn has_doc(&self) -> bool {
        self.origin.is_some() || self.pending.is_some()
    }

    /// Exchanges the active document's fields with `d`'s.
    fn swap_doc(&mut self, d: &mut Doc) {
        use std::mem::swap;
        swap(&mut self.origin, &mut d.origin);
        swap(&mut self.worker, &mut d.worker);
        swap(&mut self.pending, &mut d.pending);
        swap(&mut self.loaded, &mut d.loaded);
        swap(&mut self.error, &mut d.error);
        swap(&mut self.offline, &mut d.offline);
        swap(&mut self.status, &mut d.status);
        swap(&mut self.status_seen, &mut d.status_seen);
        swap(&mut self.access, &mut d.access);
        swap(&mut self.shown, &mut d.shown);
        swap(&mut self.texture, &mut d.texture);
        swap(&mut self.placed, &mut d.placed);
        swap(&mut self.popup, &mut d.popup);
        swap(&mut self.model_view, &mut d.model_view);
        swap(&mut self.last_action, &mut d.last_action);
        swap(&mut self.answers, &mut d.answers);
        swap(&mut self.calls, &mut d.calls);
        swap(&mut self.info, &mut d.info);
        swap(&mut self.info_rev, &mut d.info_rev);
        swap(&mut self.output, &mut d.output);
        swap(&mut self.files, &mut d.files);
        swap(&mut self.cmd, &mut d.cmd);
        swap(&mut self.refused, &mut d.refused);
        swap(&mut self.ended, &mut d.ended);
        swap(&mut self.failed, &mut d.failed);
        swap(&mut self.outside, &mut d.outside);
        swap(&mut self.autosave, &mut d.autosave);
        // what is typed, read or scrolled goes by names two documents may share
        swap(&mut self.formula, &mut d.formula);
        swap(&mut self.filters, &mut d.filters);
        swap(&mut self.selection, &mut d.selection);
        swap(&mut self.panes.format, &mut d.format);
        swap(&mut self.bookmarks, &mut d.bookmarks);
        swap(&mut self.sync, &mut d.sync);
        swap(&mut self.scroll, &mut d.scroll);
        swap(&mut self.gantt, &mut d.gantt);
        swap(&mut self.rows, &mut d.rows);
        swap(&mut self.cells, &mut d.cells);
        swap(&mut self.words, &mut d.words);
        swap(&mut self.drill.role, &mut d.drill_role);
    }

    /// The active document's state, leaving the fields empty.
    fn take_doc(&mut self) -> Doc {
        let mut d = Doc::default();
        self.swap_doc(&mut d);
        d
    }

    /// Makes document `i` the active one.
    pub fn switch_doc(&mut self, i: usize) {
        if i == self.active || i >= self.docs.len() {
            return;
        }
        let cur = self.take_doc();
        if let Some(slot) = self.docs.get_mut(self.active) {
            *slot = cur;
        }
        if let Some(slot) = self.docs.get_mut(i) {
            let mut d = std::mem::take(slot);
            self.swap_doc(&mut d);
        }
        self.active = i;
        self.page_tabs = PageTabs::default();
        self.confirm = None;
    }

    /// Closes document `i`, asking first when it has unsaved edits.
    pub fn ask_close(&mut self, i: usize) {
        let (tabs, _) = self.doc_tabs();
        match tabs.get(i) {
            Some((_, true)) => self.confirm = Some(Confirm::CloseDoc(i)),
            Some(_) => self.close_doc(i),
            None => {}
        }
    }

    /// Closes document `i` (its source stops); the next one becomes active.
    pub fn close_doc(&mut self, i: usize) {
        if i >= self.docs.len() {
            return;
        }
        if i == self.active {
            drop(self.take_doc());
            self.docs.remove(i);
            if self.docs.is_empty() {
                self.active = 0;
            } else {
                self.active = i.min(self.docs.len() - 1);
                if let Some(slot) = self.docs.get_mut(self.active) {
                    let mut d = std::mem::take(slot);
                    self.swap_doc(&mut d);
                }
            }
        } else {
            self.docs.remove(i);
            if i < self.active {
                self.active -= 1;
            }
        }
        self.page_tabs = PageTabs::default();
        if let Some(Confirm::CloseDoc(_)) = self.confirm {
            self.confirm = None;
        }
        self.let_go();
    }

    /// A document closed: what the window's caches hold of it goes too, instead of staying until
    /// another report takes its place.
    fn let_go(&mut self) {
        self.visual_values.forget();
        self.focus_view = crate::focus::FocusCache::default();
        self.mobile.forget();
        self.panes.forget_trees();
        self.canvas.forget();
        let shown = self.loaded.iter();
        let seqs: Vec<u64> = shown
            .chain(self.docs.iter().filter_map(|d| d.loaded.as_ref()))
            .map(|l| l.seq)
            .collect();
        if let Some(p) = &mut self.pages {
            p.keep_only(&seqs);
        }
    }

    // --- commands -------------------------------------------------------------------------

    /// The tag the next command gets.
    pub fn next_tag(&self) -> u64 {
        self.tag.saturating_add(1)
    }

    /// Sends a viewer export of the active document's view to its source (`action`:
    /// `{action: "export_data" | "export_pdf", …}`, [`Request::Export`], the browser on a server,
    /// [`crate::shell::Shell::view_exports`]); the answer, the export command `id`'s result once
    /// the browser has the file, is kept as `task`'s output ([`Then::Output`]). False when no
    /// document is open.
    pub fn export_view(&mut self, id: &'static str, action: Value, task: &'static str) -> bool {
        let Some(w) = &self.worker else {
            self.error = Some(
                self.lang
                    .t("Open a file first.", "Ouvrez d'abord un fichier.")
                    .to_string(),
            );
            return false;
        };
        self.tag = self.tag.saturating_add(1);
        let tag = self.tag;
        w.send(Request::Export { tag, action });
        self.output = Some((task, None));
        if self.calls.len() >= 256 {
            self.calls.remove(0);
        }
        self.calls.push((tag, id, Then::Output(task)));
        true
    }

    /// Sends a request of the active document's source that is neither a command nor an export
    /// (`request` is given its tag); its answer goes to `then`, as `id`. False when no document
    /// is open.
    pub(crate) fn send_then(
        &mut self,
        id: &'static str,
        request: impl FnOnce(u64) -> Request,
        then: Then,
    ) -> bool {
        let Some(w) = &self.worker else {
            return false;
        };
        self.tag = self.tag.saturating_add(1);
        let tag = self.tag;
        w.send(request(tag));
        if self.calls.len() >= 256 {
            self.calls.remove(0);
        }
        self.calls.push((tag, id, then));
        true
    }

    /// The tag of the last command [`App::run`] sent.
    pub(crate) fn last_tag(&self) -> u64 {
        self.tag
    }

    /// The first of the commands sent and not answered yet whose id is one of `among`.
    pub(crate) fn oldest_call(&self, among: &[&str]) -> Option<u64> {
        self.calls.iter().find(|c| among.contains(&c.1)).map(|c| c.0)
    }

    /// The command sent and not answered yet whose answer goes to `then`.
    pub(crate) fn call_for(&self, then: &Then) -> Option<u64> {
        self.calls.iter().find(|c| c.2 == *then).map(|c| c.0)
    }

    /// Stops the command `tag` sent, when it can be stopped (`source::CallFlags`): it answers
    /// that it was cancelled.
    pub(crate) fn cancel_call(&self, tag: u64) {
        if let Some(w) = &self.worker {
            w.cancel_call(tag);
        }
    }

    /// Whether command `id` runs without a document, in a session of its own ([`crate::shell::Shell::without_file`]).
    pub(crate) fn runs_alone(&self, id: &str) -> bool {
        [crate::options_dialog::NETWORK_PROXY, crate::kept_page::KEPT].contains(&id)
            && self.worker.is_none()
            && self.shell.without_file.is_some()
    }

    /// The snapshot's revision, where others may edit the same session: a server's workspace.
    pub fn shared_revision(&self) -> Option<u64> {
        self.workspace()?;
        self.loaded.as_ref()?.snap.get("revision")?.as_u64()
    }

    /// Runs an engine command on the active document's source; `then` says what to do with the
    /// answer. False when no document is open.
    pub fn run(&mut self, c: Call, then: Then) -> bool {
        if self.runs_alone(c.id)
            && let Some(run) = &self.shell.without_file
        {
            self.tag = self.tag.saturating_add(1);
            let result = run(c.id, &c.params);
            self.calls.push((self.tag, c.id, then));
            // (answered in the next frame, as a session answers: whoever asked waits for the tag)
            self.alone.push(Update::Ran {
                tag: self.tag,
                result,
            });
            return true;
        }
        if self.worker.is_none() {
            self.error = Some(
                self.lang
                    .t("Open a file first.", "Ouvrez d'abord un fichier.")
                    .to_string(),
            );
            return false;
        }
        // the DAX query and TMDL script tabs go to the session first, so the save writes them
        if matches!(c.id, "file.save" | "file.save_as" | "project.new") {
            crate::dax_query::flush(self);
            crate::tmdl_view::flush(self);
        }
        let mut c = c;
        // (what a dialog writes back is what it read when it opened: others may have edited since)
        if let (Some(read), Some(o)) = (self.cmd.read_at, c.params.as_object_mut())
            && !o.contains_key(actions::READ_REVISION)
        {
            o.insert(actions::READ_REVISION.into(), Value::from(read));
        }
        let Some(w) = &self.worker else {
            return false;
        };
        self.tag = self.tag.saturating_add(1);
        let tag = self.tag;
        self.cmd.flash.sent(c.id);
        w.send(Request::Command {
            tag,
            id: c.id.to_string(),
            params: c.params.clone(),
        });
        if let Then::Output(task) | Then::Download(task, _) | Then::Print(task, _) = &then {
            self.output = Some((*task, None));
        }
        if self.calls.len() >= 256 {
            self.calls.remove(0);
        }
        self.calls.push((tag, c.id, then));
        if self.sent.len() >= MAX_SENT {
            self.sent.remove(0);
        }
        // a password, key or token goes to the session, never into this history
        if [crate::get_data::CREDENTIALS, crate::options_dialog::NETWORK_PROXY].contains(&c.id) {
            for k in ["password", "key", "token", "secret_access_key", "session_token"] {
                if let Some(pw) = c.params.get_mut(k) {
                    *pw = Value::Null;
                }
            }
        }
        self.sent.push(c);
        true
    }

    /// Saves the open file (`file.save`); a file never saved goes to Save As.
    pub fn save(&mut self) {
        if self.source_path().is_empty() {
            let mut bs = Backstage::new(backstage::Page::Export);
            bs.task = backstage::Task::SaveAs;
            self.backstage = Some(bs);
            return;
        }
        self.run(actions::file_save(), Then::Nothing);
    }

    /// Reads `file.inspect` for the Info page once per revision.
    pub fn inspect_if_needed(&mut self) {
        let rev = self
            .loaded
            .as_ref()
            .and_then(|l| l.snap.get("revision").and_then(Value::as_u64));
        if self.worker.is_some() && rev.is_some() && self.info_rev != rev {
            self.info_rev = rev;
            self.run(actions::file_inspect(), Then::Inspect);
        }
    }

    /// The server workspace of this window: the browser page's, or the server the desktop is
    /// connected to.
    pub fn workspace(&self) -> Option<String> {
        self.shell.workspace.clone().or_else(|| match &self.origin {
            // the desktop connected to a server (the browser page names its own, or has none)
            Some(Origin::Remote(s)) if self.shell.caps.connect => Some(s.workspace.clone()),
            _ => None,
        })
    }

    /// Asks the source for the server workspace's files (Open > Browse).
    pub fn list_files(&mut self) {
        self.files = None;
        if let Some(w) = &self.worker {
            w.send(Request::ListFiles);
        } else {
            self.files = Some(Err(self
                .lang
                .t("Not connected.", "Pas de connexion.")
                .to_string()));
        }
    }

    /// Opens a workspace file, kept in Recent: in a tab of its own in the browser (a document
    /// view on the server, beside the other tabs), in the server tab's session on the desktop.
    pub fn open_ws_file(&mut self, rel: &str) {
        if self.shell.ws_tabs
            && let Some(ws) = self.shell.workspace.clone()
        {
            let now = self.now();
            self.prefs.add_ws_recent(&ws, rel, now);
            self.save_prefs();
            self.open_origin(Origin::Workspace {
                ws,
                file: rel.to_string(),
            });
            return;
        }
        if self.run(actions::file_open(rel), Then::Nothing) {
            if let Some(ws) = self.shell.workspace.clone() {
                let now = self.now();
                self.prefs.add_ws_recent(&ws, rel, now);
                self.save_prefs();
            }
            self.close_backstage_now = true;
            self.backstage = None;
        }
    }

    /// Opens a recent file: a path on the desktop, a workspace file in the browser.
    pub fn open_recent(&mut self, r: &Recent) {
        match &r.ws {
            None => self.open_path(Path::new(&r.path)),
            Some(ws) if self.shell.workspace.as_ref() == Some(ws) => self.open_ws_file(&r.path),
            Some(ws) => {
                self.error = Some(crate::tr!(
                    self.lang,
                    "This file belongs to another workspace: {ws}",
                    "Ce fichier appartient à un autre espace de travail : {ws}",
                    ws
                ));
            }
        }
    }

    /// New project `name`: in a folder the user picks, opened in a new tab (from `template`, a
    /// `.pbit`, when given); without a folder dialog (the browser), at the workspace's root in the
    /// open session. False when nothing was started.
    pub fn new_project(&mut self, name: &str, template: Option<PathBuf>) -> bool {
        if self.shell.pick_folder.is_some() {
            if self.dialog_open() {
                return false;
            }
            self.new_project_folder = Some((name.to_string(), template));
            return self.new_project_picked(true);
        }
        self.run(actions::project_new(".", name, &self.ui_tag), Then::Nothing)
    }

    /// New project's folder dialog, every frame: once the folder is picked (on a later frame
    /// with the desktop's dialogs), the project opens in a new tab and the File view closes;
    /// cancelled, nothing happens. True when it opened.
    fn new_project_picked(&mut self, go: bool) -> bool {
        if self.new_project_folder.is_none() {
            return false;
        }
        let key = egui::Id::unique("app.new_project");
        let Some(dir) = self.pick_folder_at(key, go) else {
            if !self.asking(key) {
                self.new_project_folder = None;
            }
            return false;
        };
        let Some((name, template)) = self.new_project_folder.take() else {
            return false;
        };
        let now = self.now();
        self.prefs.add_recent(&dir.join(format!("{name}.pbip")), now);
        self.save_prefs();
        self.open_origin(Origin::New {
            dir,
            name,
            template,
            lang: self.ui_tag.clone(),
        });
        self.close_backstage_now = true;
        true
    }

    /// The caller's access to the active document ended: nothing of the report stays in the
    /// window (its snapshot, its drawing, the dialogs and menus over it), only the document's
    /// source, which may connect again (an embedding page's renewed token).
    fn end_access(&mut self) {
        let page = self.shown_page_name();
        let old = self.take_doc();
        self.origin = old.origin;
        self.worker = old.worker;
        self.access = old.access;
        self.ended = true;
        // back on the same page if the access comes back
        self.start_page = page.or(self.start_page.take());
        self.backstage = None;
        self.palette = None;
        self.form = None;
        self.confirm = None;
    }

    /// The name of the page shown.
    fn shown_page_name(&self) -> Option<String> {
        let pages = page_tabs::tab_pages(&self.loaded.as_ref()?.snap);
        pages.get(self.active_page()).map(|p| p.name.clone())
    }

    /// Takes in one update of the active document's source.
    fn handle(&mut self, u: Update) {
        use crate::discard::own;
        use crate::engine_words::said;
        match u {
            // (its last words: the status bar says that it stops)
            Update::Loading(_) | Update::Reading(..) | Update::Writing(_) | Update::Drawing(..)
                if crate::stop_ui::asked(self) => {}
            Update::Status(s) => self.status = own(s),
            Update::Loading(table) => {
                self.status = crate::tr!(
                    self.lang,
                    "Loading the data of {table}…",
                    "Chargement des données de {table}…",
                    table,
                );
            }
            Update::Reading(table, rows) => {
                let rows = rows.to_string();
                self.status = crate::tr!(
                    self.lang,
                    "Loading {table}, rows read: {rows}…",
                    "Chargement de {table}, lignes lues : {rows}…",
                    table,
                    rows,
                );
            }
            Update::Writing(Some((table, rows))) => {
                let rows = rows.to_string();
                self.status = crate::tr!(
                    self.lang,
                    "Writing {table}, rows: {rows}…",
                    "Écriture de {table}, lignes : {rows}…",
                    table,
                    rows,
                );
            }
            Update::Drawing(done, of) => {
                let (done, of) = (done.to_string(), of.to_string());
                self.status = crate::tr!(
                    self.lang,
                    "Drawing the pages, {done} of {of}…",
                    "Dessin des pages, {done} sur {of}…",
                    done,
                    of,
                );
            }
            Update::Writing(None) => {
                self.status = self
                    .lang
                    .t("Putting the file together…", "Assemblage du fichier…")
                    .to_string();
            }
            Update::Snapshot(mut l) => {
                // one counter for every document: the page cache never mixes two files
                self.seq = self.seq.saturating_add(1);
                l.seq = self.seq;
                crate::follow::keep(self, &mut l);
                crate::play::keep(self, &mut l);
                let first = self.loaded.is_none() && l.snap.get("model").is_some_and(Value::is_object);
                crate::visual_scroll::searched(self, &l.snap);
                crate::flash::note(self, &l.snap);
                // (a window that turns the pages itself edits its snapshot: `follow`, `play`)
                if !self.shell.view_only && !self.playing() {
                    self.kept.keep(&l.snap);
                    self.kept.keep(&l.assets);
                }
                crate::same_page::keep(self, &l);
                // said in each snapshot until the changes are in: taken once
                let told = |l: &Loaded| crate::other_program::told(&l.snap);
                let outside = told(&l) && !self.loaded.as_ref().is_some_and(told);
                if let Some(l) = crate::play::hold(self, l) {
                    self.loaded = Some(l);
                }
                if outside && self.outside.is_none() {
                    crate::other_program::bring_in(self);
                }
                // the server answers again: its failure is over (a refused command's `✕` stays, and
                // a file that does not open, whose empty session follows)
                let was = std::mem::take(&mut self.offline);
                if was.counts() && self.error.as_ref().is_some_and(|e| !e.starts_with('✕')) {
                    self.error = None;
                } else {
                    // (until the file reads, `Update::Read`)
                    self.offline.said = was.said;
                }
                // a cross-report drillthrough waiting for this report
                crate::drill::cross_ready(self);
                // a .pbids file opened: Get data shows its source (Desktop's Navigator)
                if first
                    && let Some(Origin::Local { path, .. }) = self.origin.as_ref()
                    && path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("pbids"))
                {
                    let p = path.display().to_string();
                    crate::get_data::open_pbids(self, &p);
                }
                crate::import_notes::arrived(self);
            }
            Update::Error(e) => {
                let e = said(self.lang, &own(e)).into_owned();
                self.offline.said = Some(e.clone());
                self.error = Some(e);
                self.offline.on = true;
            }
            Update::Read => {
                let said = std::mem::take(&mut self.offline).said;
                if said.is_some() && self.error == said {
                    self.error = None;
                }
            }
            Update::Outside(what) => crate::other_program::arrived(self, own(what)),
            Update::Offline { wait_ms } => {
                self.offline = Offline {
                    on: true,
                    wait_ms: Some(wait_ms),
                    until: None,
                    said: self.offline.said.take(),
                };
            }
            Update::Ended => self.end_access(),
            Update::Reopened => self.start_page = self.shown_page_name().or(self.start_page.take()),
            Update::Connected { access } => {
                self.access = Some(access);
                self.error = None;
                self.offline = Offline::default();
                self.ended = false;
                // a server's reader goes to the viewer (crate::reading)
                crate::reading::on_access(self);
            }
            Update::Interacted(r) => {
                let r = own(r);
                self.answers = self.answers.saturating_add(1);
                if let Ok(v) = &r {
                    crate::rich::interacted(self, v);
                    crate::drill::interacted(self, v);
                }
                if crate::phone_home::answered(self, &r) {
                    // (the home says why)
                } else if let Err(e) = r {
                    // the viewer's refused-action message: `✕ reason`
                    self.error = Some(format!("✕ {}", said(self.lang, &e)));
                }
            }
            Update::Files(r) => self.files = Some(r),
            Update::Limits { views_per_user } => {
                // the first tab follows the workspace's session; each other one is a view
                let cap = views_per_user.saturating_add(1).clamp(1, crate::shell::MAX_DOCS);
                self.shell.max_docs = cap;
            }
            Update::Refused(why) => {
                self.refused = true;
                self.strip_note = Some(clip(&said(self.lang, &why), 300));
            }
            Update::Ran { tag, result } => {
                let Some(pos) = self.calls.iter().position(|c| c.0 == tag) else {
                    return;
                };
                let (_, id, then) = self.calls.remove(pos);
                // (a window of a visual's rows is large, and kept as it came)
                let result = match then {
                    Then::Rows(_) => result,
                    _ => own(result),
                };
                self.answers = self.answers.saturating_add(1);
                let stopped = crate::stop_ui::answered(self, tag, id, result.as_ref().err());
                let error = self.error.clone().filter(|_| stopped);
                if result.is_err() && !stopped {
                    self.cmd.flash.refused();
                }
                // the message of a command that failed goes once the command succeeds
                if result.is_ok()
                    && self
                        .failed
                        .take_if(|f| f.0 == id)
                        .is_some_and(|f| self.error == Some(f.1))
                {
                    self.error = None;
                }
                let dragged = (id == "relationship.add")
                    .then(|| self.model_view.dragged.take())
                    .flatten();
                if id == "objects.import"
                    && let Ok(v) = &result
                {
                    crate::import_notes::imported(self, v);
                }
                // the save would refuse it, much later
                if let Ok(v) = &result
                    && let Some(edits) = v.pointer("/legacy_layout/edits").and_then(Value::as_array)
                {
                    let edits: Vec<&str> = edits.iter().filter_map(Value::as_str).collect();
                    self.error = Some(crate::tr!(
                        self.lang,
                        "⚠ This file keeps its report in the older layout, which has no place for this edit: saving will be refused. Undo it, or use Save As: the report is then converted. ({edits})",
                        "⚠ Ce fichier garde son rapport dans l'ancienne mise en page, qui n'a pas de place pour cette modification : l'enregistrement sera refusé. Annulez-la, ou utilisez Enregistrer sous : le rapport est alors converti. ({edits})",
                        edits = clip(&edits.join("; "), 300)
                    ));
                }
                // what a heat grid changed in the model is said, wherever it was asked
                if id == crate::heat_grid_ui::COMMAND
                    && let Ok(v) = &result
                {
                    crate::heat_grid_ui::answered(self, v);
                }
                // a privacy level the user set in a local session is kept in the settings
                if id == crate::source_settings::PRIVACY
                    && self.local_session()
                    && let Ok(v) = &result
                    && self.prefs.set_privacy(v)
                {
                    self.save_prefs();
                }
                // the file saved under another name is the open one: Recent has it
                if id == "file.save_as"
                    && self.local_session()
                    && let Some(path) = result.as_ref().ok().and_then(|v| v.get("saved")?.as_str())
                {
                    let (path, now) = (PathBuf::from(path), self.now());
                    self.prefs.add_recent(&path, now);
                    self.save_prefs();
                }
                // (an embed token is shown by its dialog only, never kept for the control channel)
                if self.control.awaits(tag) && !matches!(then, Then::Embed(_)) {
                    if self.answered.len() >= 8 {
                        drop(self.answered.remove(0));
                    }
                    self.answered.push((tag, result.clone()));
                }
                // (the control channel keeps the engine's words; the script's window reads the line
                // number in them first)
                let result = match then {
                    Then::Tmdl(_) => result,
                    _ => result.map_err(|e| crate::engine_words::refusal(self.lang, id, e)),
                };
                match (then, result) {
                    (Then::Output(task), r) => self.output = Some((task, Some(r))),
                    (Then::Download(task, file), r) => {
                        if r.is_ok()
                            && let Some(d) = &self.shell.download
                        {
                            d(&file);
                        }
                        self.output = Some((task, Some(r)));
                    }
                    (Then::Print(task, file), r) => {
                        if r.is_ok()
                            && let Some(p) = &self.shell.print
                        {
                            p(&file);
                        }
                        self.output = Some((task, Some(r)));
                    }
                    (Then::Inspect, r) => self.info = Some(r),
                    (Then::Show(id), r) if crate::data_age::refused(self, id, &r) => {}
                    (Then::Show(id), r) if crate::file_access::refused(self, id, &r) => {}
                    (Then::Show(id), r) if crate::source_settings::refused(self, id, &r) => {}
                    (Then::Show(id), r) if crate::large_results::refused(self, id, &r) => {}
                    (Then::LargeResults, r) => crate::large_results::answer(self, r),
                    (Then::Show(crate::data_load::REFRESH), r) => crate::data_load::refreshed(self, r),
                    (Then::Loaded(said), r) => crate::data_load::answer(self, said, r),
                    (Then::FileAccess, r) => crate::file_access::answer(self, r),
                    (Then::DataFolder, r) => crate::data_age::answer(self, r),
                    (Then::Show(id), r) => {
                        self.cmd.view = None;
                        self.cmd.result = Some((id, Some(r)));
                    }
                    (Then::Form, r) => crate::form::answer(self, tag, r),
                    (Then::Lookup(_), r) => crate::form::looked_up(self, tag, r),
                    (Then::MapKeys, r) => crate::map_keys::answer(self, tag, r),
                    (Then::Recovery(what), r) => crate::recovery::answer(self, what, r),
                    (Then::FilterValues(field, rev), r) => {
                        crate::filters_pane::values_answer(self, &field, rev, r)
                    }
                    (Then::Embed(step), r) => crate::embed_tokens::answer(self, step, r),
                    (Then::FrameExport, r) => crate::reading::frame_exported(self, r),
                    (Then::Formula(step), r) => crate::formula::answer(self, step, r),
                    (Then::Data(step), r) => crate::data_view::answer(self, step, r),
                    (Then::Rows(step), r) => crate::visual_rows::answer(self, step, r),
                    (Then::PhoneFigure(key), r) => crate::phone_filters::figure_answer(self, key, r),
                    (Then::PhoneValues(of, text), r) => {
                        crate::phone_filters::values_answer(self, &of, &text, r)
                    }
                    (Then::CopyCells(step), r) => crate::cell_select::answer(self, step, r),
                    (Then::Rich(step), r) => crate::rich::answer(self, step, r),
                    (Then::Perf(id), r) => crate::perf_pane::answer(self, id, r),
                    (Then::Problems(rev, bpa, check), r) => {
                        crate::problems_pane::answer(self, rev, bpa, check, r)
                    }
                    (Then::VisualCalc, r) => crate::viscalc_dialog::answer(self, r),
                    (Then::VisualCalcPreview(asked), r) => {
                        crate::viscalc_dialog::preview_answer(self, &asked, r)
                    }
                    (Then::Autodetect, r) => crate::autodetect::answer(self, r),
                    (Then::ParamEdit, r) => crate::param_edit::answer(self, r),
                    (Then::Diagnostics, r) => crate::backstage::diagnostics_answer(self, r),
                    (Then::DateTable, r) => crate::date_table_dialog::answer(self, r),
                    (Then::MarkDate(step), r) => crate::mark_date_dialog::answer(self, step, r),
                    (Then::Databases(revision), r) => {
                        // unread, the cards show none
                        let found = r.map(|v| crate::model_view::databases_of(&v)).unwrap_or_default();
                        self.model_view.databases = Some((revision, found));
                    }
                    (Then::Aggs, r) => crate::aggs_dialog::answer(self, r),
                    (Then::Icon, r) => crate::icon_gallery::answer(self, r),
                    (Then::ValueIcons, r) => crate::value_icons_ui::answer(self, r),
                    (Then::Rels(step), r) => crate::relationships_dialog::answer(self, step, r),
                    (Then::Roles(step), r) => crate::roles_dialog::answer(self, step, r),
                    (Then::DaxQuery(step), r) => crate::dax_query::answer(self, step, r),
                    (Then::Tmdl(step), r) => crate::tmdl_view::answer(self, step, r),
                    (Then::Bulk(step), r) => crate::bulk_dialog::answer(self, step, r),
                    (Then::Translations(step), r) => crate::translations_dialog::answer(self, step, r),
                    (Then::Macros(step), r) => crate::macros_dialog::answer(self, step, r),
                    (Then::ValueStyles(step), r) => crate::value_styles_dialog::answer(self, step, r),
                    (Then::GroupValues, r) => crate::group_dialog::values_answer(self, r),
                    (Then::Moments(table, column), r) => crate::date_axis::answer(self, table, column, r),
                    (Then::QuickValues(column), r) => crate::quick_dialog::values_answer(self, column, r),
                    (Then::GetData(step), r) => crate::get_data::answer(self, step, r),
                    (Then::SourceSettings(step), r) => crate::source_settings::answer(self, step, r),
                    (Then::Kept, r) => crate::kept_page::answer(self, r),
                    (Then::Pq(step), r) => crate::pq_editor::answer(self, step, r),
                    (
                        Then::FormatProps {
                            page,
                            visual,
                            revision,
                        },
                        r,
                    ) => crate::format_pane::props_answer(self, page, visual, revision, r),
                    (Then::FormatEdit { page, visual }, r) => {
                        crate::format_pane::edit_answer(self, &page, &visual, r)
                    }
                    (Then::Outside { over }, r) => crate::other_program::answer(self, over, r),
                    (Then::SizeMove, r) => crate::size_card::answer(&mut self.panes.format.size, &r),
                    (Then::FormatValues { field, revision }, r) => {
                        crate::format_pane::values_answer(self, field, revision, r)
                    }
                    // columns dropped on each other that no many-to-one relates: the dialog, where
                    // the cardinality its message speaks of is chosen
                    (Then::Nothing, Err(_)) if let Some(ends) = dragged => {
                        crate::relationships_dialog::open_new(self, ends);
                    }
                    (_, Err(e)) => {
                        // the command by its name; its id for a developer
                        let what = match crate::registry::find(id) {
                            Some(c) if !self.prefs.developer => c.text(self.lang),
                            _ => id,
                        };
                        let text = format!("✕ {what}: {}", clip(&said(self.lang, &e), 600));
                        if id == "file.save" {
                            self.outside = crate::other_program::refused(&e);
                        }
                        self.failed = Some((id, text.clone()));
                        self.error = Some(text);
                    }
                    // tables that came back without their rows
                    (Then::Nothing, Ok(v)) if matches!(id, "edit.undo" | "edit.redo") => {
                        let first = v.get("warnings").and_then(|w| w.get(0));
                        if let Some(why) = first.and_then(Value::as_str) {
                            self.error = Some(format!("⚠ {}", clip(&said(self.lang, why), 600)));
                        }
                    }
                    // the file holds what BIcraft alone draws (G256, docs/dev/right-to-left.md)
                    (Then::Nothing, Ok(v)) if id == "file.save" && self.turned_for_desktop() => {
                        self.status = crate::filter_pane_ui::saved_turned(self.lang, &v);
                    }
                    (Then::Nothing, Ok(_)) if id == "file.save" && self.any_rtl() => {
                        self.status = self
                            .lang
                            .t(
                                "Saved. Power BI Desktop will show this report from left to right: only BIcraft draws it from right to left.",
                                "Enregistré. Power BI Desktop affichera ce rapport de gauche à droite : seul BIcraft le dessine de droite à gauche.",
                            )
                            .to_string();
                    }
                    (Then::Nothing, Ok(_)) => {}
                    (Then::Clipboard, Ok(v)) => crate::canvas::copied(self, &v),
                    (Then::SelectPasted, Ok(v)) => crate::canvas::pasted(self, &v),
                    (Then::FieldsReplaced, Ok(v)) => crate::fields_dialog::replaced(self, &v),
                    (Then::QuickMade, Ok(v)) => crate::quick_dialog::made(self, &v),
                    (Then::SelectVisual, Ok(v)) => {
                        if let (Some(page), Some(visual)) = (
                            v.get("page").and_then(Value::as_str),
                            v.get("visual").and_then(Value::as_str),
                        ) {
                            self.cmd.visual = Some(crate::ribbon::VisualSel {
                                page: page.to_string(),
                                visual: visual.to_string(),
                            });
                        }
                    }
                    (Then::Duplicate { key, name }, Ok(spec)) => {
                        match actions::duplicate_from_spec(&spec, &key, &name) {
                            Ok(c) => {
                                self.run(c, Then::Nothing);
                            }
                            Err(e) => self.error = Some(format!("✕ {e}")),
                        }
                    }
                    (Then::ShowPage, Ok(v)) => {
                        let name = ["name", "page"]
                            .iter()
                            .find_map(|k| v.get(*k).and_then(Value::as_str))
                            .or_else(|| v.as_str())
                            .map(str::to_string);
                        if let Some(name) = name {
                            self.interact(json!({"action": "page", "page": name}));
                        }
                    }
                }
                if stopped {
                    // (what the user asked for is no failure)
                    self.error = error;
                    self.failed = None;
                    self.status = crate::stop_ui::stopped_text(self);
                }
            }
        }
    }

    pub(crate) fn save_prefs(&mut self) {
        let mut kept = self.prefs.to_json();
        // the system's high contrast, followed while the app runs, is not the user's theme
        if let Some((theme, report)) = self.before_system_contrast
            && let Some(o) = kept.as_object_mut()
        {
            o.insert("theme".into(), Value::from(theme.name()));
            o.insert("report_contrast".into(), Value::from(report));
        }
        if let Some(store) = &self.shell.prefs
            && let Err(e) = store.save(&kept)
        {
            self.status = e;
        }
    }

    /// Whether the active document's session runs in this process (a file, a new project, a
    /// recovered model), not on a server.
    pub(crate) fn local_session(&self) -> bool {
        matches!(
            self.origin,
            Some(
                Origin::Local { .. }
                    | Origin::New { .. }
                    | Origin::Recovered { .. }
                    | Origin::Template { .. }
            )
        )
    }

    /// What the shell can do.
    pub fn caps(&self) -> Caps {
        self.shell.caps
    }

    /// Sends a `view.interact` action to the source (a matrix's expand and collapse while editing
    /// go to `visual.expand` instead, [`crate::drill::route`]).
    pub fn interact(&mut self, action: Value) {
        if self.shell.view_only {
            crate::follow::act(self, &action);
            return;
        }
        if action.get("action").and_then(Value::as_str) == Some(crate::point_keys::OPEN_LINK) {
            crate::rich::interacted(self, &action);
            return;
        }
        if crate::drill::route(self, &action) {
            return;
        }
        crate::play::sent(self, &action);
        if let Some(w) = &self.worker {
            self.last_action = Some(action.clone());
            w.send(Request::Interact(action));
        }
    }

    /// Starts the page renderer and the active document's pending source; both call `notify` when
    /// they have something to show. Each frame does it: a shell calls it before its window is
    /// there, so that the file is read and its data computed while the window is made.
    pub fn start(&mut self, notify: &Notify) {
        if self.pages.is_none() {
            self.pages = Some(if self.sync_render {
                Pages::synchronous(crate::pages::font_book_with(self.faces.shared()))
            } else {
                Pages::threaded(Arc::clone(notify), self.faces.shared())
            });
        }
        self.start_pending(notify);
    }

    /// Starts the active document's pending source.
    fn start_pending(&mut self, notify: &Notify) {
        if let Some(o) = self.pending.take() {
            self.worker = Some(Worker::start(
                o.clone(),
                Arc::clone(notify),
                &self.shell.start_source,
            ));
            self.origin = Some(o);
            // the user's privacy levels, kept in the settings, apply in every local session
            if self.local_session() {
                for l in self.prefs.privacy.clone() {
                    self.run(
                        crate::actions::Call {
                            id: crate::source_settings::PRIVACY,
                            params: l.params(),
                        },
                        Then::Nothing,
                    );
                }
            }
            self.loaded = None;
            self.shown = None;
            self.texture = None;
            self.error = None;
            self.offline = Offline::default();
            self.access = None;
            self.popup = None;
            self.model_view = ModelView::default();
            self.calls.clear();
            self.info = None;
            self.info_rev = None;
            self.output = None;
            self.files = None;
            self.cmd = crate::ribbon::DocUi::default();
            self.cmd.problems.open = std::mem::take(&mut self.problems_wanted);
            self.filters = crate::filters_pane::FiltersUi::default();
            self.selection = crate::selection_pane::SelectionUi::default();
            self.formula = crate::formula::FormulaBar::default();
            self.refused = false;
            self.autosave = crate::recovery::Clock::default();
            if self.docs.is_empty() {
                self.docs.push(Doc::default());
                self.active = 0;
            }
        }
    }

    /// Starts a pending source and takes in what the sources and the renderer sent.
    pub fn logic(&mut self, ctx: &egui::Context) {
        if timings::on() && self.frames < timed_frames() {
            self.frames = self.frames.saturating_add(1);
            timings::mark(&format!("frame {} starts", self.frames));
        }
        self.os = ctx.os();
        crate::press::note(self, ctx);
        if !self.fonts {
            crate::fonts::install(ctx);
            ctx.add_plugin(crate::egui_names::Names);
            ctx.add_plugin(crate::press::Held::new(self.shell.hand.take()));
            #[cfg(test)]
            {
                ctx.add_plugin(crate::tests::greyed::Greyed::default());
                ctx.add_plugin(crate::tests::named::Named::default());
            }
            self.fonts = true;
        }
        crate::egui_names::follow(ctx, self.lang, &self.window_name());
        crate::parts::follow(self, ctx);
        crate::faces::follow(self, ctx);
        let c = ctx.clone();
        let notify: Notify = Arc::new(move || c.request_repaint());
        self.start(&notify);
        // a document opened while another was opening: start its source too
        for i in 0..self.docs.len() {
            if i != self.active
                && self.docs.get(i).is_some_and(|d| d.pending.is_some())
                && let Some(slot) = self.docs.get_mut(i)
            {
                let mut d = std::mem::take(slot);
                self.swap_doc(&mut d);
                self.start_pending(&notify);
                self.swap_doc(&mut d);
                if let Some(slot) = self.docs.get_mut(i) {
                    *slot = d;
                }
            }
        }
        if let Some(w) = &self.worker {
            w.set_shown(true);
        }
        for d in &self.docs {
            if let Some(w) = &d.worker {
                w.set_shown(false);
            }
        }
        let updates = self.worker.as_ref().map(Worker::poll).unwrap_or_default();
        for u in std::mem::take(&mut self.alone).into_iter().chain(updates) {
            self.handle(u);
        }
        if self.loaded.is_none() {
            crate::formula::forget(ctx);
        }
        if let Some(p) = &mut self.pages {
            p.receive();
        }
        // here too: a window that another covers runs this and draws nothing
        self.kept.sweep();
        // a text an answer asked to copy (About's diagnostics)
        if let Some(text) = self.copy_out.take() {
            ctx.copy_text(text);
        }
        // the other documents' sources keep running: take in what they sent, each in turn
        for i in 0..self.docs.len() {
            if i == self.active {
                continue;
            }
            let ups = self
                .docs
                .get(i)
                .and_then(|d| d.worker.as_ref())
                .map(Worker::poll)
                .unwrap_or_default();
            if ups.is_empty() {
                continue;
            }
            if let Some(slot) = self.docs.get_mut(i) {
                let mut d = std::mem::take(slot);
                self.swap_doc(&mut d);
                for u in ups {
                    self.handle(u);
                }
                self.swap_doc(&mut d);
                if let Some(slot) = self.docs.get_mut(i) {
                    *slot = d;
                }
            }
        }
        // a tab whose source the server refused closes (the tab strip says why)
        for i in (0..self.docs.len()).rev() {
            let refused = if i == self.active {
                self.refused
            } else {
                self.docs.get(i).is_some_and(|d| d.refused)
            };
            if refused {
                self.close_doc(i);
            }
        }
        // the control channel's requests run here, between frames, as the UI's own clicks
        crate::control::pump(self, ctx);
        self.age_status(ctx);
        // autosave: every open document, not only the one shown
        crate::recovery::tick(self, ctx);
        for i in 0..self.docs.len() {
            if i == self.active {
                continue;
            }
            if let Some(slot) = self.docs.get_mut(i) {
                let mut d = std::mem::take(slot);
                self.swap_doc(&mut d);
                crate::recovery::tick(self, ctx);
                self.swap_doc(&mut d);
                if let Some(slot) = self.docs.get_mut(i) {
                    *slot = d;
                }
            }
        }
        let title = self.window_title();
        if title != self.title {
            match &self.shell.set_title {
                Some(set) => set(ctx, &title),
                None => ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone())),
            }
            self.title = title;
        }
        if !self.shell.caps.open_files {
            return;
        }
        // files dropped on the window
        let dropped: Option<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .find(|p| !p.as_os_str().is_empty())
        });
        if let Some(p) = dropped {
            self.open_path(&p);
        }
    }

    /// A status message tells of the document as it was when it came ("Saved automatically"): it goes once the document
    /// has changed since or the user does something else, but not before it could be read, and after a while by itself.
    /// What a command says of its own progress stays as long as it runs.
    fn age_status(&mut self, ctx: &egui::Context) {
        if self.status.is_empty() {
            self.status_seen = None;
            return;
        }
        let now = ctx.input(|i| i.time);
        let revision = self
            .loaded
            .as_ref()
            .and_then(|l| l.snap.get("revision").and_then(Value::as_u64));
        let (since, then) = match &self.status_seen {
            Some((text, since, then)) if *text == self.status => (*since, *then),
            _ => {
                self.status_seen = Some((self.status.clone(), now, revision));
                return;
            }
        };
        if then == revision && !self.calls.is_empty() {
            return;
        }
        // (the line of a refresh has a button beside it)
        let told = self
            .cmd
            .told
            .as_ref()
            .is_some_and(|(line, _)| *line == self.status);
        let acts = !told
            && ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::PointerButton { pressed: true, .. }
                            | egui::Event::Key { pressed: true, .. }
                    )
                })
            });
        let stays = match then == revision && !acts {
            true => LONGEST_STATUS_SECS,
            false => crate::action_words::SHOWN_SECS,
        };
        let left = since + stays - now;
        if left <= 0.0 {
            self.status.clear();
            self.status_seen = None;
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
        }
    }

    /// The window's title (tests).
    pub fn title(&self) -> &str {
        &self.title
    }

    /// The window's name for a screen reader: the title without its dot (Save says that there are
    /// unsaved changes), so that an edit does not have it read again.
    fn window_name(&self) -> String {
        let title = self.window_title();
        let name = title.trim_start_matches("● ");
        if self.origin.is_none() {
            return name.to_string();
        }
        format!("{name} - BIcraft")
    }

    /// The window's title: `● file` (`●` when the model or the report has unsaved edits; with
    /// the revision number, `· rev N`, for a developer), the origin's name until the first
    /// snapshot, `BIcraft` when nothing is open.
    pub fn window_title(&self) -> String {
        let Some(o) = &self.origin else {
            return "BIcraft".to_string();
        };
        let Some(l) = &self.loaded else {
            return clip(&o.label(), 200);
        };
        let snap = &l.snap;
        let path = snap.pointer("/source/path").and_then(Value::as_str).unwrap_or("");
        let base = path.rsplit(['/', '\\']).next().unwrap_or("");
        let base = if base.is_empty() {
            o.label()
        } else {
            base.to_string()
        };
        let dirty = ["model", "report", "queries"]
            .iter()
            .any(|k| snap.pointer(&format!("/dirty/{k}")).and_then(Value::as_bool) == Some(true));
        let mut title = format!("{}{}", if dirty { "● " } else { "" }, clip(&base, 200));
        if self.prefs.developer {
            let rev = snap.get("revision").and_then(Value::as_u64).unwrap_or(0);
            title.push_str(&format!(" · rev {rev}"));
        }
        title
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        // the fonts `logic` installed apply from the next pass: until then the app's families
        // (semibold, bold) do not exist and egui would refuse to lay text out in them
        if !crate::fonts::installed(ui.ctx()) {
            ui.ctx().request_repaint();
            return;
        }
        // the keyboard's sections, dialogs and focus ring (crate::keyboard)
        crate::keyboard::begin(self, ui.ctx());
        self.window_ui(ui);
        crate::keyboard::finish(self, ui.ctx());
        crate::faces::after(self, ui.ctx());
        self.kept.sweep();
        if let Some(p) = &mut self.pages {
            p.kept.sweep();
        }
        if timings::on() && self.frames < timed_frames() {
            timings::mark(&format!("frame {} laid out", self.frames));
        }
    }

    /// The system's high contrast turned on or off while the app runs ([`Shell::system_contrast`]):
    /// on, the window goes to the high-contrast theme with the report pages in high contrast, as
    /// at start; off, it goes back to the theme and pages it had, unless a theme was chosen
    /// meanwhile. The preferences keep the theme the user had.
    pub fn system_contrast_changed(&mut self, on: bool) {
        if on {
            if self.prefs.theme != Brightness::HighContrast {
                self.before_system_contrast = Some((self.prefs.theme, self.prefs.report_contrast));
                self.prefs.theme = Brightness::HighContrast;
                self.prefs.report_contrast = true;
            }
        } else if let Some((theme, report)) = self.before_system_contrast.take()
            && self.prefs.theme == Brightness::HighContrast
        {
            self.prefs.theme = theme;
            self.prefs.report_contrast = report;
        }
    }

    /// The window's chrome, its view and its dialogs.
    fn window_ui(&mut self, ui: &mut egui::Ui) {
        self.poll_dialogs(ui.ctx());
        self.open_picked(false);
        self.new_project_picked(false);
        if let Some(on) = self.shell.system_contrast.as_mut().and_then(|next| next()) {
            self.system_contrast_changed(on);
        }
        self.show_logo(ui.ctx());
        if self.applied != Some(self.prefs.theme) {
            theme::apply(ui.ctx(), &Tokens::of(self.prefs.theme));
            self.applied = Some(self.prefs.theme);
            // the new style applies from the next pass: this one would lay the window out in
            // egui's default spacing, and what it sizes stays (a pane grows to fit its content
            // and keeps that width), so the picture would depend on what was on screen at that
            // frame. Draw nothing and run the next pass at once.
            ui.ctx().request_discard("the theme applies from the next pass");
            ui.ctx().request_repaint();
            return;
        }
        if std::mem::take(&mut self.keyboard.close_top) {
            crate::keyboard::press_escape(ui.ctx());
        }
        let playing = crate::play::frame(self, ui.ctx());
        crate::phone_home::follow(self, ui.ctx());
        crate::phone_filters::follow(self, ui.ctx());
        crate::phone_visual::follow(self, ui.ctx());
        if self.ended {
            crate::reading::ended_view(self, ui);
            return;
        }
        // the reading views (crate::reading): the page the app URL named is shown once the report
        // is there
        crate::reading::apply_start_page(self);
        let chrome = self.chrome;
        // (the viewer of a page without commands has the Model view too, to read)
        let model = self.shell.no_commands && chrome == Chrome::Viewer && self.tab == Tab::Model;
        if chrome.reading() && self.tab != Tab::Report && !model {
            self.show_tab(Tab::Report);
        }
        let home = crate::phone_home::shown(self, ui.ctx());
        // the editing shortcuts are the full app's (the reading views' keys are their own)
        if home {
            crate::phone_home::show(self, ui);
            self.dialogs(ui);
            return;
        }
        if chrome.reading() {
            crate::reading::keys(self, ui);
        } else {
            self.shortcuts(ui);
        }
        if let Chrome::Report { tabs, .. } = chrome {
            crate::view_as::served_banner(self, ui);
            crate::view_as::banner(self, ui);
            let visual = crate::phone_visual::shown(self, ui.ctx());
            if visual {
                crate::phone_visual::bar(self, ui);
            } else if !playing {
                crate::reading::frame_toolbar(self, ui);
            }
            if tabs && self.report_loaded() && !visual {
                crate::reading::page_tabs(self, ui);
            }
            self.main_view(ui);
            crate::phone_sheet::show(self, ui.ctx());
            crate::reading::said(self, ui);
            if playing {
                crate::play::bar(self, ui);
            } else if !visual {
                crate::reading::exit_control(self, ui);
            }
            self.dialogs(ui);
            return;
        }
        // a window as narrow as a phone has one bar for a reader (not over the File view's pages)
        let phone = crate::phone::reads(self, ui.ctx()) && self.backstage.is_none();
        // on its side, that bar has the page tabs and the messages too
        let folded = phone && crate::phone::frame(self, ui.ctx()) == Some(crate::phone::Frame::Lying);
        let visual = phone && crate::phone_visual::shown(self, ui.ctx());
        if visual {
            crate::phone_visual::bar(self, ui);
        } else if phone {
            crate::phone::bar(self, ui);
        } else {
            self.title_row(ui);
        }
        let t = Tokens::of(self.prefs.theme);
        if chrome == Chrome::Full && !self.docs.is_empty() {
            let r = egui::Panel::top("bicraft-doc-tabs")
                .exact_size(DOC_TABS_H)
                .frame(egui::Frame::NONE.fill(t.chrome))
                .show(ui, |ui| self.doc_tab_strip(ui));
            crate::keyboard::section(self, ui, Section::Ribbon, r.response.rect);
        }
        // the File view: opened from its tab, and the start screen of a shell that opens files
        let caps = self.shell.caps;
        let start = !self.has_doc() && self.loaded.is_none() && (caps.open_files || caps.connect);
        if start && self.backstage.is_none() {
            self.backstage = Some(Backstage::new(backstage::Page::Home));
        }
        if self.backstage.is_some() {
            backstage::show(self, ui);
            self.popup = None;
            crate::options_dialog::show(self, ui.ctx());
            self.connect_ui(ui.ctx());
            self.confirm_ui(ui.ctx());
            crate::recovery::prompt(self, ui.ctx());
            crate::other_program::show(self, ui.ctx());
            crate::form::show(self, ui.ctx());
            crate::palette::show(self, ui.ctx());
            return;
        }
        if chrome == Chrome::Full {
            self.ribbon(ui);
        } else if !phone {
            crate::reading::toolbar(self, ui);
        }
        crate::view_as::served_banner(self, ui);
        crate::view_as::banner(self, ui);
        if chrome == Chrome::Full {
            crate::optimize_ui::banner(self, ui);
            crate::repair_banner::banner(self, ui);
        }
        crate::interactions::gone_banner(self, ui);
        // the status bar spans the window; the view rail stands above it, left of the rest
        if folded && self.tab == Tab::Report && self.report_loaded() {
            // (the bar has the message)
        } else if visual {
            // (its bar too)
        } else if phone {
            crate::phone::status(self, ui);
        } else {
            self.status_bar(ui);
        }
        if chrome == Chrome::Full {
            crate::view_rail::show(self, ui);
        }
        let report_shown = self.tab == Tab::Report && self.report_loaded();
        if report_shown {
            crate::panes::show(self, ui);
        } else {
            crate::panes::show_problems(self, ui);
        }
        // beside the panes, which stay where they are when it comes: a box ticked in the Data pane is
        // still under the pointer. The DAX query and TMDL views have their own editor
        if chrome == Chrome::Full && !matches!(self.tab, Tab::Query | Tab::Tmdl) {
            crate::formula::show(self, ui);
        }
        if report_shown && chrome == Chrome::Viewer {
            if phone && !folded && !visual {
                crate::phone_foot::show(self, ui);
            } else if !folded && !visual {
                crate::reading::page_tabs(self, ui);
            }
        } else if report_shown {
            let r = egui::Panel::bottom("bicraft-page-tabs")
                .exact_size(page_tabs::TABS_H)
                .frame(
                    egui::Frame::NONE
                        .fill(t.chrome)
                        .inner_margin(egui::Margin::symmetric(8, 0)),
                )
                .show(ui, |ui| page_tabs::show(self, ui));
            crate::keyboard::section(self, ui, Section::PageTabs, r.response.rect);
        }
        self.main_view(ui);
        crate::phone_sheet::show(self, ui.ctx());
        self.dialogs(ui);
    }

    /// Whether the active document's snapshot has a report.
    pub(crate) fn report_loaded(&self) -> bool {
        self.loaded
            .as_ref()
            .is_some_and(|l| l.snap.get("report").is_some_and(Value::is_object))
    }

    /// The view in the middle of the window.
    fn main_view(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::of(self.prefs.theme);
        let main = egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(t.canvas))
            .show(ui, |ui| {
                // (pages that turn by themselves say that the server is out of reach in their own bar)
                let told = self.playing() && self.out_of_reach();
                if let Some(e) = self.error.clone().filter(|_| !told) {
                    let l = self.lang;
                    egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            if widgets::error_bar(ui, "window", &e, l.t("Close", "Fermer")) {
                                self.error = None;
                            }
                        });
                }
                if self.origin.is_none() && self.loaded.is_none() {
                    self.start_screen(ui);
                    return;
                }
                match self.tab {
                    // (never `Validation`: `show_tab` opens the Problems pane instead)
                    Tab::Report | Tab::Validation => self.report(ui),
                    Tab::Data => crate::data_view::show(self, ui),
                    Tab::Model => self.model(ui),
                    Tab::Query => crate::dax_query::show(self, ui),
                    Tab::Tmdl => crate::tmdl_view::show(self, ui),
                }
            });
        crate::keyboard::section(self, ui, Section::Main, main.response.rect);
    }

    /// The menus, windows and dialogs over the view.
    fn dialogs(&mut self, ui: &mut egui::Ui) {
        self.cmd.read_at =
            match self.cmd.writes_back() || self.form.is_some() || self.panes.format.cf.is_some() {
                true => self.cmd.read_at.or_else(|| self.shared_revision()),
                false => None,
            };
        crate::panes::finish(self, ui.ctx());
        self.popup_ui(ui.ctx());
        crate::rich::windows(self, ui.ctx());
        crate::param_dialog::show(self, ui.ctx());
        crate::date_table_dialog::show(self, ui.ctx());
        crate::mark_date_dialog::show(self, ui.ctx());
        crate::file_access::show(self, ui.ctx());
        crate::large_results::show(self, ui.ctx());
        crate::data_age::show(self, ui.ctx());
        crate::folder_menu::show(self, ui.ctx());
        crate::icon_gallery::show(self, ui.ctx());
        crate::value_icons_ui::show(self, ui.ctx());
        crate::viscalc_dialog::show(self, ui.ctx());
        crate::group_dialog::show(self, ui.ctx());
        crate::fields_dialog::show(self, ui.ctx());
        crate::quick_dialog::show(self, ui.ctx());
        crate::bulk_dialog::show(self, ui.ctx());
        crate::translations_dialog::show(self, ui.ctx());
        crate::value_styles_dialog::show(self, ui.ctx());
        crate::macros_dialog::show(self, ui.ctx());
        crate::view_as::show(self, ui.ctx());
        crate::embed_tokens::show(self, ui.ctx());
        crate::relationships_dialog::show(self, ui.ctx());
        crate::autodetect::show(self, ui.ctx());
        crate::param_edit::show(self, ui.ctx());
        crate::roles_dialog::show(self, ui.ctx());
        crate::perspective_dialog::show(self, ui.ctx());
        crate::theme_dialog::show(self, ui.ctx());
        crate::custom_visuals::show(self, ui.ctx());
        crate::storage_ui::show(self, ui.ctx());
        crate::refresh_policy_dialog::show(self, ui.ctx());
        crate::aggs_dialog::show(self, ui.ctx());
        crate::get_data::show(self, ui.ctx());
        crate::import_notes::show(self, ui.ctx());
        crate::options_dialog::show(self, ui.ctx());
        crate::source_settings::show(self, ui.ctx());
        crate::enter_data::show(self, ui.ctx());
        crate::pq_editor::show(self, ui.ctx());
        crate::form::show(self, ui.ctx());
        crate::ribbon::result_ui(self, ui.ctx());
        self.connect_ui(ui.ctx());
        self.confirm_ui(ui.ctx());
        crate::recovery::prompt(self, ui.ctx());
        crate::other_program::show(self, ui.ctx());
        crate::palette::show(self, ui.ctx());
    }

    /// The document tabs under the title row: the file name, an amber dot with unsaved edits, ×
    /// to close (a middle click too), `+` for the File view; Ctrl+Tab and Ctrl+Shift+Tab switch.
    fn doc_tab_strip(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let t = Tokens::of(self.prefs.theme);
        let (tabs, active) = self.doc_tabs();
        let mut switch = None;
        let mut close = None;
        let mut plus = false;
        let rect = ui.max_rect();
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    pos2(rect.min.x + 8.0, rect.min.y + 2.0),
                    pos2(rect.max.x - 8.0, rect.max.y),
                ))
                .layout(egui::Layout::left_to_right(egui::Align::Max)),
        );
        row.spacing_mut().item_spacing.x = 2.0;
        egui::ScrollArea::horizontal()
            .id_salt("bicraft-doc-tabs")
            .max_width(
                (row.available_width() - 34.0 - if self.strip_note.is_some() { 360.0 } else { 0.0 })
                    .max(60.0),
            )
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(&mut row, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (i, (name, dirty)) in tabs.iter().enumerate() {
                        let on = i == active;
                        let label = clip(name, 40);
                        let font = if on { theme::bold(12.0) } else { theme::font(12.0) };
                        let tw = ui.fonts_mut(|f| {
                            f.layout_no_wrap(label.clone(), theme::bold(12.0), t.text)
                                .size()
                                .x
                        });
                        let w = tw + 24.0 + 22.0 + if *dirty { 12.0 } else { 0.0 };
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(w, DOC_TABS_H - 4.0), Sense::click());
                        crate::widgets::is_tab(&resp, on, name);
                        let p = ui.painter();
                        let shape = CornerRadius {
                            nw: 6,
                            ne: 6,
                            sw: 0,
                            se: 0,
                        };
                        if on {
                            p.rect_filled(r, shape, t.card);
                            p.rect_filled(
                                Rect::from_min_size(r.min, Vec2::new(r.width(), 2.0)),
                                CornerRadius::same(1),
                                t.accent,
                            );
                        } else if resp.hovered() {
                            p.rect_filled(r, shape, t.hover);
                        }
                        let mut x = r.min.x + 12.0;
                        if *dirty {
                            p.circle_filled(pos2(x + 3.0, r.center().y), 3.5, t.accent);
                            x += 12.0;
                        }
                        p.text(
                            pos2(x, r.center().y),
                            egui::Align2::LEFT_CENTER,
                            &label,
                            font,
                            t.text,
                        );
                        let resp = resp.on_hover_text(if *dirty {
                            format!(
                                "{name} · {}",
                                l.t("unsaved changes", "modifications non enregistrées")
                            )
                        } else {
                            name.clone()
                        });
                        let xr =
                            Rect::from_center_size(pos2(r.max.x - 14.0, r.center().y), Vec2::splat(18.0));
                        let x_resp =
                            ui.interact(xr, ui.scope_id().with(("bicraft-doc-close", i)), Sense::click());
                        let close_label = crate::tr!(l, "Close {name}", "Fermer {name}", name);
                        x_resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, &close_label)
                        });
                        if x_resp.hovered() {
                            ui.painter().rect_filled(xr, CornerRadius::same(4), t.pressed);
                        }
                        if on || resp.hovered() || x_resp.hovered() {
                            crate::icons::paint(ui.painter(), xr.shrink(4.0), Icon::Close, t.text_dim, false);
                        }
                        if x_resp.clicked() || resp.middle_clicked() {
                            close = Some(i);
                        } else if resp.clicked() && !on {
                            switch = Some(i);
                        }
                    }
                });
            });
        let (r, resp) = row.allocate_exact_size(Vec2::new(26.0, DOC_TABS_H - 4.0), Sense::click());
        let label = l.t("Open or create a file", "Ouvrir ou créer un fichier");
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
        if resp.hovered() {
            row.painter().rect_filled(r, CornerRadius::same(4), t.hover);
        }
        crate::icons::paint(
            row.painter(),
            Rect::from_center_size(r.center(), Vec2::splat(14.0)),
            Icon::Plus,
            t.text,
            false,
        );
        if resp.on_hover_text(label).clicked() {
            plus = true;
        }
        // why a tab could not open (the server's limit or 503 answer); a click dismisses it
        if let Some(note) = self.strip_note.clone() {
            row.add_space(8.0);
            let text = RichText::new(format!("⚠ {}", clip(&note, 160)))
                .font(theme::font(12.0))
                .color(t.text);
            let resp = row
                .add(egui::Label::new(text).sense(Sense::click()).truncate())
                .on_hover_text(format!(
                    "{note}\n{}",
                    l.t("Click to dismiss.", "Cliquez pour fermer.")
                ));
            if resp.clicked() {
                self.strip_note = None;
            }
        }
        if let Some(i) = close {
            self.ask_close(i);
        } else if let Some(i) = switch {
            self.switch_doc(i);
        }
        if plus {
            self.backstage = Some(Backstage::new(backstage::Page::Home));
        }
    }

    /// The confirmation dialog (DeckCraft's dialog: primary then Cancel, Enter, Escape).
    fn confirm_ui(&mut self, ctx: &egui::Context) {
        crate::typed_path::show(self, ctx);
        let l = self.lang;
        let Some(c) = self.confirm.clone() else { return };
        let (title, text, ok) = match &c {
            Confirm::DeletePage { label, .. } => (
                l.t("Delete page", "Supprimer la page"),
                crate::tr!(
                    l,
                    "Delete “{label}” and its visuals?",
                    "Supprimer “{label}” et ses visuels ?",
                    label = clip(label, 80)
                ),
                l.t("Delete", "Supprimer"),
            ),
            Confirm::CloseDoc(i) => {
                let name = self.doc_tabs().0.get(*i).map(|t| t.0.clone()).unwrap_or_default();
                (
                    l.t("Unsaved changes", "Modifications non enregistrées"),
                    crate::tr!(
                        l,
                        "Close “{name}” without saving?",
                        "Fermer “{name}” sans enregistrer ?",
                        name = clip(&name, 80)
                    ),
                    l.t("Close without saving", "Fermer sans enregistrer"),
                )
            }
            Confirm::Template { name, .. } => {
                let doc = self
                    .doc_tabs()
                    .0
                    .get(self.active)
                    .map(|t| t.0.clone())
                    .unwrap_or_default();
                (
                    l.t("Unsaved changes", "Modifications non enregistrées"),
                    crate::tr!(
                        l,
                        "Replace “{doc}” with the template “{name}” without saving?",
                        "Remplacer “{doc}” par le modèle “{name}” sans enregistrer ?",
                        doc = clip(&doc, 80),
                        name = clip(name, 80)
                    ),
                    l.t("Replace without saving", "Remplacer sans enregistrer"),
                )
            }
            Confirm::TmdlUpgrade {
                from, to, objects, ..
            } => (
                l.t(
                    "Compatibility level upgrade",
                    "Mise à niveau du niveau de compatibilité",
                ),
                crate::tr!(
                    l,
                    "The model is at compatibility level {from}. These need level {to}:\n\n{list}\n\nRaise the model to level {to} and apply the script? An older version of Power BI Desktop may no longer open it.",
                    "Le modèle est au niveau de compatibilité {from}. Ces éléments demandent le niveau {to} :\n\n{list}\n\nPasser le modèle au niveau {to} et appliquer le script ? Une version plus ancienne de Power BI Desktop pourrait ne plus l'ouvrir.",
                    from,
                    to,
                    list = clip(&objects.join("\n"), 600)
                ),
                l.t("Upgrade and apply", "Mettre à niveau et appliquer"),
            ),
        };
        let mut go = false;
        let mut cancel = crate::keyboard::escape(ctx);
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, -40.0))
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                ui.label(text);
                let primary = widgets::Primary {
                    label: ok,
                    enabled: true,
                    why: "",
                };
                let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
                go = footer.ok() || ui.input(|i| i.key_pressed(egui::Key::Enter));
                cancel |= footer.cancel.clicked();
            });
        if go {
            self.confirm = None;
            match c {
                Confirm::DeletePage { name, .. } => {
                    self.run(actions::page_remove(&name), Then::Nothing);
                }
                Confirm::CloseDoc(i) => {
                    // closed without saving: its recovery journal goes too (the command runs on
                    // that document's source, so a background tab is brought forward for it)
                    let back = self.active;
                    self.switch_doc(i);
                    crate::recovery::discard_current(self);
                    self.close_doc(i);
                    if back != i {
                        self.switch_doc(if back > i { back - 1 } else { back });
                    }
                }
                Confirm::Template { id, .. } => crate::template_gallery::create(self, &id),
                Confirm::TmdlUpgrade { tab, script, .. } => {
                    crate::tmdl_view::apply_script(self, tab, script, true);
                }
            }
        } else if cancel {
            self.confirm = None;
        }
    }

    /// Switches the view (and the ribbon) to `tab`, kept in the preferences.
    pub fn show_tab(&mut self, tab: Tab) {
        // the Validation view is gone: its old links open the Problems pane
        if tab == Tab::Validation {
            crate::panes::open_pane(self, crate::panes::Pane::Problems);
            return;
        }
        self.tab = tab;
        self.ribbon_tab = crate::ribbon::tab_of(tab);
        let name = tab.name().to_string();
        if self.prefs.tab != name {
            self.prefs.tab = name;
            self.save_prefs();
        }
    }

    /// The interface in the language of `tag`, or in the system's when it is empty, kept in the
    /// preferences. The text of the visuals follows in the window's own sessions, and in the page of a
    /// server's reader ([`Shell::tell_language`]); a server's session keeps its language.
    pub fn set_language(&mut self, tag: &str) {
        self.prefs.language = tag.to_string();
        self.save_prefs();
        let tag = if tag.is_empty() {
            self.system_tag.clone()
        } else {
            tag.to_string()
        };
        self.speak(&tag);
    }

    /// The interface and the text of the visuals in the language of `tag`, as [`App::set_language`]
    /// without keeping it: an embedded report whose site gives it another.
    pub fn speak(&mut self, tag: &str) {
        self.ui_tag = tag.to_string();
        let told = self.shell.tell_language.as_ref().map(|tell| tell(tag));
        self.lang = Lang::from_tag(&self.ui_tag);
        crate::parts::choose(self);
        self.tag = self.tag.saturating_add(1);
        let request = |tag| Request::Command {
            tag,
            id: "view.set_language".into(),
            params: serde_json::json!({ "ui_language": self.ui_tag }),
        };
        let mut open = vec![(&mut self.origin, &mut self.pending, &self.worker)];
        open.extend(
            self.docs
                .iter_mut()
                .map(|d| (&mut d.origin, &mut d.pending, &d.worker)),
        );
        for (origin, pending, worker) in open {
            if let Some(o) = pending {
                o.set_lang(&self.ui_tag);
            }
            let own = origin.as_mut().is_some_and(|o| o.set_lang(&self.ui_tag));
            match worker {
                Some(w) if own => w.send(request(self.tag)),
                // the server writes the words: the snapshot is asked again
                Some(w) if told.is_some() => w.send(Request::Reload),
                _ => {}
            }
        }
    }

    /// Light, dark or high contrast, kept in the preferences. The report pages follow: in high
    /// contrast with the high-contrast theme, as Desktop draws reports when the system is in
    /// high contrast (View › High-contrast colours changes it afterwards).
    pub fn set_theme(&mut self, b: Brightness) {
        // a theme chosen: the system's high contrast no longer decides it
        self.before_system_contrast = None;
        if self.prefs.theme != b {
            self.prefs.theme = b;
            self.prefs.report_contrast = b == Brightness::HighContrast;
            self.save_prefs();
        }
    }

    /// The logo's style, kept in the preferences.
    pub fn set_logo(&mut self, logo: Logo) {
        if self.prefs.logo != logo {
            self.prefs.logo = logo;
            self.save_prefs();
        }
    }

    /// Puts the logo on the window and its icon (or the browser's tab) when it changed: the one
    /// being tried in Options, else the one kept.
    fn show_logo(&mut self, ctx: &egui::Context) {
        let tried = self.cmd.options.as_ref().and_then(|d| d.logo);
        let now = (tried.unwrap_or(self.prefs.logo), logo::window_px(ctx));
        if self.applied_logo == Some(now) {
            return;
        }
        self.applied_logo = Some(now);
        logo::choose(ctx, now.0);
        match &self.shell.set_icon {
            Some(set) => set(now.0),
            None => logo::set_window_icon(ctx, now.0, now.1),
        }
    }

    /// The title row: the mark and quick access, the document and its pills, the actions.
    fn title_row(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let t = Tokens::of(self.prefs.theme);
        if crate::phone::narrow(ui.ctx()) {
            self.narrow_title_row(ui);
            return;
        }
        let r = egui::Panel::top("bicraft-title")
            .exact_size(TITLE_H)
            .frame(egui::Frame::NONE.fill(t.chrome))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let mut left = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_max(
                            pos2(rect.min.x + 10.0, rect.min.y),
                            pos2(rect.center().x, rect.max.y),
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                left.spacing_mut().item_spacing.x = 2.0;
                let (r, _) = left.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                theme::paint_logo(left.painter(), r);
                left.add_space(8.0);
                // (an author's: the reading views have no file command)
                if !self.chrome.reading() {
                    crate::title_row::quick_access(self, &mut left);
                }
                // the document and its pills, centred
                let (name, pills) = self.header();
                let font = theme::font(13.0);
                let name_w = ui.fonts_mut(|f| f.layout_no_wrap(name.clone(), font.clone(), t.text).size().x);
                let pills_w: f32 = pills
                    .iter()
                    .map(|(s, _, _)| {
                        ui.fonts_mut(|f| f.layout_no_wrap(s.clone(), theme::font(11.0), t.text).size().x)
                            + 34.0
                    })
                    .sum();
                let w = (name_w + pills_w + 8.0).min(rect.width() * 0.5);
                let mut mid = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_center_size(
                            rect.center(),
                            Vec2::new(w + 4.0, rect.height()),
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                mid.set_clip_rect(mid.max_rect());
                mid.spacing_mut().item_spacing.x = 6.0;
                let tip = self.source_path();
                let r = mid.label(RichText::new(&name).font(font).color(t.text));
                if !tip.is_empty() {
                    r.on_hover_text(tip);
                }
                for (s, dot, tip) in pills {
                    let r = widgets::pill(&mut mid, &s, dot, true);
                    if !tip.is_empty() {
                        r.on_hover_text(tip);
                    }
                }
                // the actions, right to left
                let mut right = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_max(
                            pos2(rect.center().x, rect.min.y),
                            pos2(rect.max.x - 10.0, rect.max.y),
                        ))
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                right.spacing_mut().item_spacing.x = 6.0;
                // right to left: search, the theme and Settings, the saved file
                // the command palette is the editor's (the reading views run no command)
                if !self.chrome.reading() {
                    // (Firefox keeps the first for a private window)
                    let mut shortcut = crate::chord_label::keys("Ctrl+Shift+P", l, right.ctx().os());
                    if self.caps().reserved_keys {
                        let also = crate::chord_label::keys("Alt+Q", l, right.ctx().os());
                        shortcut = format!("{shortcut}, {also}");
                    }
                    let search = crate::tr!(
                        l,
                        "Search commands ({shortcut})",
                        "Rechercher une commande ({shortcut})",
                        shortcut
                    );
                    if widgets::icon_toggle(&mut right, Icon::Search, &search, true, self.palette.is_some())
                        .clicked()
                    {
                        crate::palette::toggle(self);
                    }
                }
                crate::title_row::theme_and_settings(self, &mut right);
                crate::title_row::saved_file(self, &mut right);
            });
        crate::keyboard::section(self, ui, Section::Ribbon, r.response.rect);
    }

    /// The title row of a window as narrow as a phone: Save, Undo and Redo, the document's name in the
    /// room left, and the menu of the rest ([`crate::phone::more`]).
    fn narrow_title_row(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::of(self.prefs.theme);
        let r = egui::Panel::top("bicraft-title")
            .exact_size(TITLE_H)
            .frame(
                egui::Frame::NONE
                    .fill(t.chrome)
                    .inner_margin(egui::Margin::symmetric(10, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if !self.chrome.reading() {
                        crate::title_row::quick_access(self, ui);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        crate::phone::more(self, ui);
                        crate::phone::name(self, ui);
                    });
                });
            });
        crate::keyboard::section(self, ui, Section::Ribbon, r.response.rect);
    }

    /// The document's name and its pills (format; "Unsaved changes", with the parts in its
    /// tooltip, or "Saved"; the revision for a developer): (text, dot, tooltip).
    pub(crate) fn header(&self) -> (String, Vec<(String, Option<Color32>, String)>) {
        let t = Tokens::of(self.prefs.theme);
        let Some(o) = &self.origin else {
            return ("BIcraft".to_string(), Vec::new());
        };
        let Some(l) = &self.loaded else {
            return (clip(&o.label(), 80), Vec::new());
        };
        let snap = &l.snap;
        let path = self.source_path();
        let base = path.rsplit(['/', '\\']).next().unwrap_or("");
        let name = if base.is_empty() {
            o.label()
        } else {
            base.to_string()
        };
        let mut pills = Vec::new();
        if let Some(f) = snap
            .pointer("/source/format")
            .and_then(Value::as_str)
            .filter(|f| !f.is_empty())
        {
            let f = f.split('-').next().unwrap_or(f).to_uppercase();
            pills.push((clip(&f, 12), None, String::new()));
        }
        if self.prefs.developer
            && let Some(rev) = snap.get("revision").and_then(Value::as_u64)
        {
            pills.push((format!("rev {rev}"), None, String::new()));
        }
        if snap
            .get("version")
            .and_then(Value::as_u64)
            .is_some_and(|v| v > crate::source::SNAPSHOT_VERSION)
        {
            let l = self.lang;
            // the browser's app comes from the server: a page left open since its update is old
            let what = if self.shell.caps.connect {
                l.t(
                    "This server is newer than this app: what the app does not know is not shown. Update BIcraft.",
                    "Ce serveur est plus récent que cette application : ce qu'elle ne connaît pas n'est pas affiché. Mettez BIcraft à jour.",
                )
            } else {
                l.t(
                    "This server is newer than this page: what the page does not know is not shown. Reload the page.",
                    "Ce serveur est plus récent que cette page : ce qu'elle ne connaît pas n'est pas affiché. Rechargez la page.",
                )
            };
            let label = l.t("Newer server", "Serveur plus récent");
            pills.push((label.to_string(), Some(t.warn), what.to_string()));
        }
        let parts: Vec<&str> = ["model", "report", "queries"]
            .into_iter()
            .filter(|k| snap.pointer(&format!("/dirty/{k}")).and_then(Value::as_bool) == Some(true))
            .map(|k| match k {
                "model" => self.lang.t("model", "modèle"),
                "report" => self.lang.t("report", "rapport"),
                _ => self.lang.t("queries", "requêtes"),
            })
            .collect();
        if !parts.is_empty() {
            let label = self.lang.t("Unsaved changes", "Modifications non enregistrées");
            pills.push((label.to_string(), Some(t.accent), parts.join(", ")));
        } else if !path.is_empty() && !self.chrome.reading() {
            // (a new model has no file to be saved in yet)
            let label = self.lang.t("Saved", "Enregistré");
            pills.push((label.to_string(), None, String::new()));
        }
        (clip(&name, 80), pills)
    }

    pub(crate) fn source_path(&self) -> String {
        self.loaded
            .as_ref()
            .and_then(|l| {
                l.snap
                    .pointer("/source/path")
                    .and_then(Value::as_str)
                    .map(|s| clip(s, 400))
            })
            .unwrap_or_default()
    }

    pub(crate) fn reload(&mut self) {
        if let Some(w) = &self.worker {
            w.send(Request::Reload);
        }
    }

    /// A click on ribbon tab `rt` of the tab row: File opens the File view; Insert, Report, Data
    /// and the contextual Visual and Measure tabs show their view; the others, Modeling among
    /// them, keep the view shown (the view rail switches views). The control channel's `ui.set`
    /// too.
    pub fn select_ribbon_tab(&mut self, rt: RibbonTab) {
        if rt == RibbonTab::File {
            self.backstage = Some(Backstage::new(backstage::Page::Home));
            return;
        }
        if let Some(v) = crate::ribbon::view_of(rt) {
            self.show_tab(v);
        }
        self.ribbon_tab = rt;
    }

    /// Whether the command sent with `tag` waits for its answer (the control channel).
    pub fn waiting_for(&self, tag: u64) -> bool {
        self.calls.iter().any(|c| c.0 == tag)
    }

    /// Commands of the active document waiting for their answer.
    pub fn calls_pending(&self) -> usize {
        self.calls.len()
    }

    /// A document's source is about to start (the next frame starts it).
    pub fn opening(&self) -> bool {
        self.pending.is_some()
    }

    /// The tab row and the ribbon card.
    fn ribbon(&mut self, ui: &mut egui::Ui) {
        // the view may change elsewhere (the view rail, the shell): the ribbon follows it
        // and a contextual tab goes with its selection
        let tabs = crate::ribbon::tabs(self);
        if crate::ribbon::view_of(self.ribbon_tab).is_some_and(|v| v != self.tab)
            || !tabs.contains(&self.ribbon_tab)
        {
            self.ribbon_tab = crate::ribbon::tab_of(self.tab);
        }
        let l = self.lang;
        let t = Tokens::of(self.prefs.theme);
        let collapsed = self.prefs.ribbon_collapsed;
        let h = 30.0
            + if collapsed {
                2.0
            } else {
                widgets::RIBBON_CARD_H + 6.0
            };
        let r = egui::Panel::top("bicraft-ribbon")
            .exact_size(h)
            .frame(egui::Frame::NONE.fill(t.chrome))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                let mut row = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_min_size(
                            pos2(rect.min.x + 12.0, rect.min.y + 2.0),
                            Vec2::new(rect.width() - 24.0, 24.0),
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                row.spacing_mut().item_spacing.x = 2.0;
                // the File view (Backstage), in the accent text as Office's File tab
                let file = widgets::tab(&mut row, l.t("File", "Fichier"), false, true);
                crate::key_tips::place_tab(self, &row, RibbonTab::File, file.rect);
                if file
                    .on_hover_text(l.t(
                        "Open, save, export (Alt+F)",
                        "Ouvrir, enregistrer, exporter (Alt+F)",
                    ))
                    .clicked()
                {
                    self.backstage = Some(Backstage::new(backstage::Page::Home));
                }
                let mut toggle = false;
                // the tab shown is in sight in a window narrower than the row
                let last = egui::Id::unique("bicraft-ribbon-tab-shown");
                let shown = self.ribbon_tab;
                let moved = row.data(|d| d.get_temp(last)) != Some(shown);
                row.data_mut(|d| d.insert_temp(last, shown));
                widgets::strip(&mut row, "bicraft-ribbon-tabs", |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for rt in tabs {
                        let active = self.ribbon_tab == rt;
                        let r = widgets::tab(ui, rt.caption(l), active, rt.contextual());
                        crate::key_tips::place_tab(self, ui, rt, r.rect);
                        if active && moved {
                            r.scroll_to_me(None);
                        }
                        if r.clicked() && !active {
                            self.select_ribbon_tab(rt);
                        }
                        // a double click folds the ribbon; a click shows a folded one, and the
                        // second of the two does not fold it again. The keyboard and a screen reader,
                        // which have no double click, fold it by pressing the tab shown
                        let pressed = r.clicked() && !r.clicked_by(egui::PointerButton::Primary);
                        let unfolded = egui::Id::unique("bicraft-ribbon-unfolded");
                        let now = ui.input(|i| i.time);
                        if self.prefs.ribbon_collapsed {
                            if r.clicked() {
                                toggle = true;
                                ui.data_mut(|d| d.insert_temp(unfolded, now));
                            }
                        } else if (pressed && active)
                            || (r.double_clicked()
                                && ui
                                    .data(|d| d.get_temp::<f64>(unfolded))
                                    .is_none_or(|at| now - at > UNFOLDED))
                        {
                            toggle = true;
                        }
                    }
                });
                if toggle {
                    self.prefs.ribbon_collapsed = !self.prefs.ribbon_collapsed;
                    self.save_prefs();
                }
                if collapsed {
                    return;
                }
                let tab = self.ribbon_tab;
                let mut card = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(
                    pos2(rect.min.x + 8.0, rect.min.y + 30.0),
                    pos2(rect.max.x - 8.0, rect.max.y),
                )));
                widgets::ribbon_card(&mut card, "bicraft-ribbon-scroll", l, |ui| {
                    crate::ribbon::show(self, ui, tab);
                });
            });
        crate::keyboard::section(self, ui, Section::Ribbon, r.response.rect);
    }

    /// The status bar: the page, the status, the role, the connection, the last command, the
    /// view buttons.
    /// The status bar's zoom, right to left: the percentage, zoom in, the slider, zoom out, then
    /// Actual size, Fit width and Fit page. A view setting of this window: the file keeps the
    /// page's View › Page view.
    fn zoom_controls(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let t = Tokens::of(self.prefs.theme);
        let mode = self.view_zoom.unwrap_or_else(|| self.page_zoom());
        if crate::phone::narrow(ui.ctx()) {
            let on = mode == ViewZoom::FitWidth;
            let r = widgets::status_icon(ui, Icon::FitWidth, l.t("Fit width", "Ajuster à la largeur"), on);
            widgets::switches(&r, on);
            if r.clicked() {
                self.zoom_to(if on { ViewZoom::FitPage } else { ViewZoom::FitWidth });
            }
            return;
        }
        let now = self.placed.map_or(100.0, |p| p.zoom * 100.0);
        let pct = (now.round() as u16).clamp(ZOOM_MIN, ZOOM_MAX);
        ui.label(
            RichText::new(format!("{} %", now.round() as u32))
                .font(theme::font(12.0))
                .color(t.text_dim),
        );
        // the next step up or down from the zoom shown
        let up = (pct / ZOOM_STEP + 1).saturating_mul(ZOOM_STEP).min(ZOOM_MAX);
        let down = (pct.div_ceil(ZOOM_STEP).saturating_sub(1))
            .saturating_mul(ZOOM_STEP)
            .max(ZOOM_MIN);
        if widgets::status_icon(
            ui,
            Icon::ZoomIn,
            l.t("Zoom in on the page", "Zoom avant sur la page"),
            false,
        )
        .clicked()
        {
            self.zoom_to(ViewZoom::Percent(up));
        }
        let mut v = pct;
        ui.spacing_mut().slider_width = 96.0;
        let label = l.t("Page zoom", "Zoom de la page");
        let r = ui
            .add(egui::Slider::new(&mut v, ZOOM_MIN..=ZOOM_MAX).show_value(false))
            .on_hover_text(l.t("Page zoom (10 to 400 %)", "Zoom de la page (10 à 400 %)"));
        r.widget_info(|| egui::WidgetInfo::slider(true, f64::from(v), label));
        if r.changed() {
            self.zoom_to(ViewZoom::Percent(v));
        }
        if widgets::status_icon(
            ui,
            Icon::ZoomOut,
            l.t("Zoom out of the page", "Zoom arrière sur la page"),
            false,
        )
        .clicked()
        {
            self.zoom_to(ViewZoom::Percent(down));
        }
        ui.add_space(4.0);
        let mode = self.view_zoom.unwrap_or_else(|| self.page_zoom());
        for (z, icon, tip) in [
            (
                ViewZoom::Actual,
                Icon::Search,
                l.t("Actual size", "Taille réelle"),
            ),
            (
                ViewZoom::FitWidth,
                Icon::FitWidth,
                l.t("Fit width", "Ajuster à la largeur"),
            ),
            (
                ViewZoom::FitPage,
                Icon::FitSmall,
                l.t("Fit page", "Ajuster à la page"),
            ),
        ] {
            let r = widgets::status_icon(ui, icon, tip, mode == z);
            widgets::switches(&r, mode == z);
            if r.clicked() {
                self.zoom_to(z);
            }
        }
    }

    /// The active page's View › Page view (its `displayOption` in the snapshot).
    pub fn page_zoom(&self) -> ViewZoom {
        let page = self.active_page();
        ViewZoom::of_page(self.loaded.as_ref().and_then(|l| {
            l.snap
                .pointer(&format!("/report/pages/{page}/display_option"))
                .and_then(Value::as_str)
        }))
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let t = Tokens::of(self.prefs.theme);
        // (what a narrow window has no room for is in its menu: [`App::account`])
        let narrow = crate::phone::narrow(ui.ctx());
        let r = egui::Panel::bottom("bicraft-status")
            .exact_size(STATUS_H)
            .frame(
                egui::Frame::NONE
                    .fill(t.chrome)
                    .inner_margin(egui::Margin::symmetric(14, 0)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let names = self.page_names();
                    if self.tab == Tab::Report && !names.is_empty() {
                        let n = names.len();
                        let i = self.active_page().saturating_add(1).min(n);
                        ui.label(
                            RichText::new(crate::tr!(l, "Page {i} of {n}", "Page {i} sur {n}", i, n))
                            .font(theme::font(12.0))
                            .color(t.text_dim),
                        );
                        page_tabs::steps(self, ui);
                        crate::follow::button(self, ui);
                    }
                    // Power BI Desktop 2.160 repeats the paused banner in its status bar
                    // (a narrow window has the banner alone)
                    if !narrow && crate::optimize_ui::paused(self) {
                        ui.label(
                            RichText::new(l.t(
                                "Visual queries are paused",
                                "Les requêtes des visuels sont en pause",
                            ))
                            .font(theme::font(12.0))
                            .color(t.text_dim),
                        );
                    }
                    crate::macros_dialog::status(self, ui);
                    if let Some(s) = crate::canvas::status(self).filter(|_| !narrow) {
                        ui.label(RichText::new(s).font(theme::font(12.0)).color(t.text));
                    }
                    // a server's workspace nearly full: the next export or upload may be refused
                    let storage = self.loaded.as_ref().and_then(|x| backstage::storage(&x.snap, l));
                    if let Some((said, true)) = storage {
                        let said = crate::tr!(
                            l,
                            "Workspace storage nearly full: {said}",
                            "Stockage de l'espace de travail presque plein : {said}",
                            said
                        );
                        ui.label(RichText::new(said).font(theme::font(12.0)).color(t.text));
                    }
                    // values read from DirectQuery sources live, not from stored data
                    if self.tab == Tab::Report
                        && !narrow
                        && let Some(s) = crate::storage_ui::live_note(self)
                    {
                        ui.label(RichText::new(s).font(theme::font(12.0)).color(t.text_dim));
                    }
                    if self.tab == Tab::Data
                        && !narrow
                        && let Some(s) = crate::data_view::status(self)
                    {
                        ui.label(
                            RichText::new(clip(&s, 160))
                                .font(theme::font(12.0))
                                .color(t.text_dim),
                        );
                    }
                    // the status message is a polite live region, drawn even when empty so a
                    // screen reader knows it before it speaks (crate::keyboard announces where
                    // the focus went through it)
                    // it ends where the buttons of the last frame start
                    let right = egui::Id::unique("bicraft-status-right");
                    let taken = ui.data(|d| d.get_temp::<f32>(right)).unwrap_or(0.0);
                    let data = crate::last_state::room(self);
                    let room = (ui.available_width() - taken - data - 8.0).max(0.0);
                    self.message(ui, room);
                    crate::stop_ui::button(self, ui);
                    crate::data_load::details(self, ui);
                    crate::last_state::status(self, ui);
                    if self.pages.as_ref().is_some_and(Pages::busy) || self.faces.pending() {
                        ui.spinner();
                    }
                    // its own id: the spinner before it comes and goes, and must not take the focus off
                    // the button that made the page be drawn
                    let controls = egui::UiBuilder::new()
                        .scope_id(egui::Id::unique("bicraft-status-controls"))
                        .layout(egui::Layout::right_to_left(egui::Align::Center));
                    let r = ui.scope_builder(controls, |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if self.tab == Tab::Report && self.placed.is_some() {
                            self.zoom_controls(ui);
                            ui.add_space(8.0);
                        }
                        if self.tab == Tab::Model && self.loaded.is_some() {
                            self.model_view.zoom_controls(ui, l);
                            ui.add_space(8.0);
                        }
                        if let Some((role, writes)) = self.role().filter(|_| !narrow) {
                            if self.shell.sign_out.is_some() {
                                self.sign_out_button(ui);
                            }
                            widgets::pill(ui, role, writes.then_some(t.accent), true);
                        }
                        // an owner of a server workspace with embed tokens on
                        if !narrow && crate::embed_tokens::offered(self) {
                            let open = self.cmd.embed.is_some();
                            let r = widgets::small_button(ui, Icon::Export, l.t("Embed", "Intégrer"), true, open)
                                .on_hover_text(l.t(
                                    "Embed this report in another site: make, list and revoke tokens",
                                    "Intégrer ce rapport dans un autre site : créer, lister et révoquer des jetons",
                                ));
                            if r.clicked() {
                                crate::embed_tokens::open(self);
                            }
                        }
                        if !narrow || self.offline.on {
                            self.connection_pill(ui);
                        }
                        if !narrow && (!self.chrome.reading() || self.shell.no_commands) {
                            self.last_action(ui);
                        }
                        if let Some((label, dot, tip)) =
                            crate::recovery::status_pill(self).filter(|_| !narrow)
                        {
                            widgets::pill(ui, &label, Some(dot), false).on_hover_text(tip);
                        }
                        // the Problems pane's count; a click opens or closes the pane
                        if self.has_doc() && !self.chrome.reading() {
                            let text = crate::problems_pane::status_text(self);
                            let r = ui
                                .add(egui::Button::selectable(self.cmd.problems.open, text))
                                .on_hover_text(l.t(
                                    "Show or hide the Problems pane (the model and report checks)",
                                    "Afficher ou masquer le volet Problèmes (les vérifications du modèle et du rapport)",
                                ));
                            if r.clicked() {
                                crate::problems_pane::toggle(self);
                            }
                            crate::import_notes::button(self, ui);
                        }
                        if self.has_doc() {
                            crate::data_age::button(self, ui);
                        }
                        ui.min_rect().width()
                    });
                    ui.data_mut(|d| d.insert_temp(right, r.inner));
                });
            });
        crate::keyboard::section(self, ui, Section::Status, r.response.rect);
    }

    /// The window's message, `room` points wide: a polite live region.
    pub(crate) fn message(&mut self, ui: &mut egui::Ui, room: f32) {
        let l = self.lang;
        let t = Tokens::of(self.prefs.theme);
        let text = clip(&self.status, 160);
        crate::keyboard::live_place(ui, "bicraft-status-message", |ui| {
            ui.set_max_width(room);
            let shown = RichText::new(&text).font(theme::font(12.0)).color(t.text_dim);
            let r = ui.add(egui::Label::new(shown).truncate());
            // a cross is read as a sign, or not at all
            let said = match text.strip_prefix("✕ ") {
                Some(why) => crate::tr!(l, "Error: {why}", "Erreur : {why}", why),
                None => text.clone(),
            };
            crate::keyboard::live_region(ui.ctx(), r.id, &said);
            if self.said_by_focus.as_ref() == Some(&self.status) {
                crate::keyboard::unsaid(ui.ctx(), r.id);
            }
        });
    }

    /// The caller's role on the server, in words, and whether it may change the report.
    fn role(&self) -> Option<(&'static str, bool)> {
        let l = self.lang;
        self.access.as_deref().map(|a| match a {
            "owner" => (l.t("owner", "propriétaire"), true),
            "editor" => (l.t("editor", "éditeur"), true),
            _ => (l.t("reader", "lecteur"), false),
        })
    }

    /// Who the caller is on the server, Sign out, the connection and what else the status bar of a
    /// narrow window has no room for, in its menu ([`crate::phone::more`]).
    pub(crate) fn account(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let t = Tokens::of(self.prefs.theme);
        crate::follow::button(self, ui);
        if crate::embed_tokens::offered(self)
            && widgets::small_button(ui, Icon::Export, l.t("Embed", "Intégrer"), true, false).clicked()
        {
            crate::embed_tokens::open(self);
            ui.close();
        }
        if self.access.is_some() && self.shell.sign_out.is_some() {
            self.sign_out_button(ui);
        }
        ui.horizontal(|ui| {
            ui.set_min_height(36.0);
            ui.add_space(8.0);
            if let Some((role, writes)) = self.role() {
                widgets::pill(ui, role, writes.then_some(t.accent), true);
            }
            self.connection_pill(ui);
            if let Some((label, dot, tip)) = crate::recovery::status_pill(self) {
                widgets::pill(ui, &label, Some(dot), false).on_hover_text(tip);
            }
        });
    }

    /// Whether a server's document has no connection, or none yet: worth its place in a narrow bar.
    pub(crate) fn lost(&self) -> bool {
        self.offline.on || self.loaded.is_none()
    }

    /// Sign out (the browser on a server, [`Shell::sign_out`]): ends the page's login on the
    /// server, then the page reloads to the server's sign-in answer; says so when the sign-in is
    /// not the server's to end (a proxy's or an identity provider's).
    fn sign_out_button(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let answer = self.signing_out.as_ref().and_then(|s| s.borrow_mut().take());
        if let Some(answer) = answer {
            self.signing_out = None;
            self.status = match answer {
                Ok(0) => l
                    .t(
                        "This server did not sign you in: sign out where you signed in (your organisation's sign-in page).",
                        "Ce serveur ne vous a pas connecté : déconnectez-vous là où vous vous êtes connecté (la page de connexion de votre organisation).",
                    )
                    .to_string(),
                Ok(_) => l.t("Signed out.", "Déconnecté.").to_string(),
                Err(why) => crate::tr!(l, "Sign-out failed: {why}", "Échec de la déconnexion : {why}", why),
            };
        }
        let busy = self.signing_out.is_some();
        if busy {
            // the answer comes from the browser's fetch, outside egui's events
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        let r = widgets::small_button(ui, Icon::Lock, l.t("Sign out", "Se déconnecter"), !busy, false)
            .on_hover_text(l.t(
                "End your sign-in on this server",
                "Mettre fin à votre connexion sur ce serveur",
            ));
        if r.clicked()
            && !busy
            && let Some(out) = &self.shell.sign_out
        {
            let slot: crate::shell::SignOutSlot = Default::default();
            out(slot.clone());
            self.signing_out = Some(slot);
            self.status = l.t("Signing out…", "Déconnexion…").to_string();
        }
    }

    /// Whether the document's server is out of reach and asked again from time to time.
    pub(crate) fn out_of_reach(&self) -> bool {
        self.offline.on && self.offline.counts()
    }

    /// The seconds before it is asked again; `None` while it is.
    pub(crate) fn asks_again_in(&mut self, now: f64) -> Option<u64> {
        self.offline.left(now)
    }

    /// The connection pill of a server's document: live, offline (its source failed), with the
    /// seconds before it asks again, or connecting. A local file has no connection to show.
    pub(crate) fn connection_pill(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::of(self.prefs.theme);
        let l = self.lang;
        if !matches!(self.origin, Some(Origin::Remote(_) | Origin::Workspace { .. })) {
            return;
        }
        let offline = l.t("offline", "hors ligne");
        let (word, text, dot) = if self.offline.on {
            let counts = self.offline.counts();
            match self.offline.left(ui.input(|i| i.time)) {
                Some(n) => {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(250));
                    let text = crate::tr!(
                        l,
                        "offline, retrying in {n} s",
                        "hors ligne, nouvel essai dans {n} s",
                        n
                    );
                    (offline, text, t.err)
                }
                // the wait is over: it is asking
                None if counts => (
                    offline,
                    l.t("offline, retrying…", "hors ligne, nouvel essai…").to_string(),
                    t.err,
                ),
                None => (offline, offline.to_string(), t.err),
            }
        } else if self.loaded.is_some() {
            let live = l.t("live", "en direct");
            (live, live.to_string(), t.live)
        } else {
            let wait = l.t("connecting", "connexion");
            (wait, wait.to_string(), t.warn)
        };
        let r = widgets::pill(ui, &text, Some(dot), false);
        // named by its state alone, so a screen reader speaks when it changes and not at each
        // second counted
        crate::keyboard::live_region(ui.ctx(), r.id, word);
    }

    /// The last command pill: what it changed, in words ([`crate::action_words`]), for a few
    /// seconds, read out to a screen reader; `✓ id` or `✕ id`, as the viewer's, for a developer.
    /// Its tooltip gives its time and, for a failed one, its error.
    fn last_action(&mut self, ui: &mut egui::Ui) {
        let t = Tokens::of(self.prefs.theme);
        let (Some(doc), Some(loaded)) = (&self.origin, &self.loaded) else {
            return;
        };
        let last = loaded.snap.get("last_command");
        let (label, ok) = if self.prefs.developer {
            let id = last.and_then(|c| c.get("id")?.as_str()).filter(|s| !s.is_empty());
            let Some(id) = id else { return };
            let ok = last.and_then(|c| c.get("ok")?.as_bool()).unwrap_or(true);
            (clip(id, 60), ok)
        } else {
            let now = ui.input(|i| i.time);
            let Some((words, ok, left)) = self.said.words(doc, last, now, self.lang) else {
                return;
            };
            // a refresh that waits for an answer has not failed: its question is on the screen
            if !ok && (self.cmd.data_age.open || self.cmd.file_access.is_some()) {
                return;
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(left));
            (words, ok)
        };
        let (at, error) = if self.prefs.developer {
            crate::action_words::when_and_why(last)
        } else {
            self.said.when_and_why()
        };
        let mut tip = Vec::new();
        if let Some(at) = self.local_time(at) {
            tip.push(at);
        }
        if !ok && !error.is_empty() {
            tip.push(clip(&error, 300));
        }
        let (mark, colour) = match ok {
            true if !self.prefs.developer && self.said.mistake() => ("⚠", t.warn),
            true => ("✓", t.ok),
            false => ("✕", t.err),
        };
        let text = format!("{mark} {label}");
        // the mark is for the eye: the words say it (a failure begins with "Failed")
        let label = if self.prefs.developer && !ok {
            crate::tr!(self.lang, "Failed: {what}", "Échec : {what}", what = label)
        } else {
            label
        };
        let spoken = if ok || error.is_empty() {
            label
        } else {
            format!("{label}: {}", clip(&error, 300))
        };
        let place = ("bicraft-last-action", self.said.told());
        let r = crate::keyboard::live_place(ui, place, |ui| {
            let r = widgets::pill(ui, &text, Some(colour), false);
            crate::keyboard::live_region(ui.ctx(), r.id, &spoken);
            r
        });
        if !tip.is_empty() {
            r.on_hover_text(tip.join("\n"));
        }
    }

    /// The local time of day of a Unix instant in milliseconds (`14:32:05`, the shell's time
    /// zone, UTC without one); `None` for no instant.
    fn local_time(&self, at_ms: u64) -> Option<String> {
        let ms = i64::try_from(at_ms).ok().filter(|ms| *ms > 0)?;
        let offset = self.shell.local_offset.as_ref().and_then(|f| f(ms)).unwrap_or(0);
        let secs = ms
            .div_euclid(1000)
            .checked_add(i64::from(offset).checked_mul(60)?)?
            .rem_euclid(86_400);
        Some(format!(
            "{:02}:{:02}:{:02}",
            secs / 3600,
            secs / 60 % 60,
            secs % 60
        ))
    }

    /// Nothing open: the mark, Open and Connect, recent files and servers (DeckCraft's start
    /// screen).
    fn start_screen(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let t = Tokens::of(self.prefs.theme);
        let caps = self.shell.caps;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin { left: 40, top: 28, right: 40, bottom: 28 })
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                        theme::paint_logo(ui.painter(), r);
                        ui.add_space(6.0);
                        ui.label(RichText::new("BIcraft").font(theme::bold(26.0)).color(t.text));
                    });
                    ui.add_space(18.0);
                    if !caps.open_files && !caps.connect {
                        ui.label(RichText::new(l.t("Nothing open", "Rien d'ouvert")).font(theme::bold(16.0)));
                        return;
                    }
                    ui.horizontal(|ui| {
                        if caps.open_files
                            && widgets::primary(ui, l.t("Open a file…", "Ouvrir un fichier…"), true, "").clicked()
                        {
                            self.pick_and_open();
                        }
                        if caps.connect && ui.button(l.t("Connect to server…", "Se connecter à un serveur…")).clicked() {
                            self.connect = Some(self.connect_form(None));
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(l.t(
                            ".pbix, .pbit, .pbip (or a project folder) and .bim; or drop a file here.",
                            ".pbix, .pbit, .pbip (ou un dossier de projet) et .bim ; ou déposez un fichier ici.",
                        ))
                        .small()
                        .color(t.text_dim),
                    );
                    if caps.open_files && !self.prefs.recent_paths().is_empty() {
                        ui.add_space(18.0);
                        ui.label(RichText::new(l.t("Recent files", "Fichiers récents")).font(theme::bold(16.0)));
                        ui.add_space(4.0);
                        for p in self.prefs.recent_paths() {
                            if ui.link(clip(&p.display().to_string(), 140)).clicked() {
                                self.open_path(&p);
                            }
                        }
                    }
                    if caps.connect && !self.prefs.servers.is_empty() {
                        ui.add_space(18.0);
                        ui.label(RichText::new(l.t("Recent servers", "Serveurs récents")).font(theme::bold(16.0)));
                        ui.add_space(4.0);
                        for (u, w) in self.prefs.servers.clone() {
                            if ui.link(format!("{w} · {}", crate::source::host_of(&u))).clicked() {
                                self.connect = Some(self.connect_form(Some((u, w))));
                            }
                        }
                    }
                });
        });
    }

    fn shortcuts(&mut self, ui: &egui::Ui) {
        use egui::Key as K;
        // an open dialog has the keyboard: no key acts on what is behind it (the palette and the
        // form are windows too, with keys of their own below)
        if self.keyboard.in_dialog() && self.palette.is_none() && self.form.is_none() {
            return;
        }
        // the command palette's key, and nothing else while it or a form is open
        if crate::palette::keys(self, ui) {
            return;
        }
        use crate::keyboard::chord;
        let (save, file, next_doc, prev_doc) = ui.input(|i| {
            (
                chord(i, K::S, |m| m.command && !m.shift),
                chord(i, K::F, |m| m.alt && !m.command),
                chord(i, K::Tab, |m| m.ctrl && !m.shift),
                chord(i, K::Tab, |m| m.ctrl && m.shift),
            )
        });
        if save && self.has_doc() {
            self.save();
        }
        if file && self.backstage.is_none() {
            self.keyboard.keyboard = true;
            self.backstage = Some(Backstage::new(backstage::Page::Home));
            return;
        }
        let n = self.docs.len();
        if n > 1 && (next_doc || prev_doc) {
            let i = if next_doc {
                (self.active + 1) % n
            } else {
                (self.active + n - 1) % n
            };
            self.switch_doc(i);
        }
        if self.backstage.is_some() {
            let dialog = self.confirm.is_some()
                || self.connect.is_some()
                || self.typed_path.borrow().is_some()
                || self.backstage.as_ref().is_some_and(|b| b.new_name.is_some());
            if dialog {
                return;
            }
            // the Open dialog's key, here above all: the start screen is the File view
            if ui.input(|i| chord(i, K::O, |m| m.command)) && self.shell.caps.open_files {
                self.keyboard.keyboard = true;
                self.pick_and_open();
                return;
            }
            for k in [K::Escape, K::ArrowDown, K::ArrowUp] {
                if ui.input(|i| i.key_pressed(k)) && backstage::key(self, ui.ctx(), k) {
                    break;
                }
            }
            return;
        }
        // the DAX query view's Run (Ctrl+Enter, F5), even while its editor has the focus
        if crate::dax_query::keys(self, ui) {
            return;
        }
        // the TMDL view's Apply (Ctrl+Enter)
        if crate::tmdl_view::keys(self, ui) {
            return;
        }
        // the canvas's copy, paste, Ctrl+A and arrows (crate::canvas)
        crate::canvas::keys(self, ui);
        // the registry's chords (F5 is `model.refresh`, Delete a selected visual's)
        crate::ribbon::shortcuts(self, ui);
        let open = ui.input(|i| chord(i, K::O, |m| m.command));
        // an open menu or list takes Escape for itself: what is selected stays
        let esc = crate::keyboard::escape(ui.ctx());
        if open && self.shell.caps.open_files {
            self.keyboard.keyboard = true;
            self.pick_and_open();
        }
        // Escape in a rename box drops the rename only; the formula bar's editor takes its own
        // Escape leaves the Edit interactions mode first (the source stays selected)
        if esc
            && self.cmd.edit_interactions
            && self.panes.renaming.is_none()
            && !crate::formula::has_focus(ui.ctx())
        {
            crate::interactions::leave(self);
            return;
        }
        // Escape leaves focus mode first (the visual stays selected)
        if esc
            && crate::focus::active(self)
            && self.tab == Tab::Report
            && self.panes.renaming.is_none()
            && !crate::formula::has_focus(ui.ctx())
        {
            crate::focus_table::leave(self, ui.ctx());
            crate::focus::exit(self);
            return;
        }
        // then the spotlight
        if esc
            && crate::focus::spotlight(self).is_some()
            && self.tab == Tab::Report
            && self.panes.renaming.is_none()
            && !crate::formula::has_focus(ui.ctx())
        {
            crate::focus::end_spotlight(self);
            return;
        }
        // Escape in a text box (a Format pane box) restores the box; the selection stays
        let in_text = crate::keyboard::text_had_focus(self, ui.ctx());
        // the zones laid out by hand: the gesture first, then the mode
        if esc && !in_text && crate::zones_ui::escape(self) {
            return;
        }
        if esc && !in_text && self.panes.renaming.is_none() && !crate::formula::has_focus(ui.ctx()) {
            // a slicer's list opened from the keyboard gives the focus back to the slicer
            // (crate::slicer_items), which the focus selects again
            if let Some(v) = self
                .popup
                .as_ref()
                .filter(|p| p.keys)
                .and_then(|p| p.spec.get("visual"))
                .and_then(Value::as_str)
            {
                let id = crate::visual_focus::id(v);
                ui.ctx().memory_mut(|m| m.request_focus(id));
            }
            self.popup = None;
            self.cmd.visual = None;
            if self.tab == Tab::Model {
                self.model_view.sel = None;
            }
        }
    }

    /// File › Open: the shell's Open dialog, the file opened once picked.
    pub(crate) fn pick_and_open(&mut self) {
        self.open_picked(true);
    }

    /// The Open dialog under its key, every frame: its file opens on the frame it is picked.
    fn open_picked(&mut self, go: bool) {
        if let Some(p) = self.pick_file_at(egui::Id::unique("app.open"), go) {
            self.open_path(&p);
        }
    }

    pub(crate) fn connect_form(&self, server: Option<(String, String)>) -> ConnectForm {
        let (url, workspace) = server
            .or_else(|| self.prefs.servers.first().cloned())
            .unwrap_or_default();
        ConnectForm {
            url,
            workspace,
            token: self.shell.server_token.clone(),
        }
    }

    /// The Connect dialog (DeckCraft's dialog: centred, label column, primary then Cancel at the
    /// right, Enter connects, Escape cancels).
    fn connect_ui(&mut self, ctx: &egui::Context) {
        let l = self.lang;
        let t = Tokens::of(self.prefs.theme);
        let Some(form) = &mut self.connect else { return };
        let mut go = false;
        let mut cancel = crate::keyboard::escape(ctx);
        egui::Window::new(l.t("Connect to a BIcraft server", "Se connecter à un serveur BIcraft"))
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::new(0.0, -40.0))
            .show(ctx, |ui| {
                ui.set_min_width(340.0);
                let field = |ui: &mut egui::Ui, label: &str, edit: crate::text_box::TextEdit<'_>| {
                    ui.horizontal(|ui| {
                        let name = ui.allocate_ui_with_layout(
                            Vec2::new(120.0, 22.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_min_width(120.0);
                                ui.label(label).id
                            },
                        );
                        ui.add(edit.desired_width(220.0)).labelled_by(name.inner);
                    });
                };
                field(
                    ui,
                    l.t("Server URL", "URL du serveur"),
                    crate::text_box::TextEdit::singleline(&mut form.url).hint_text("https://bi.example.com"),
                );
                field(
                    ui,
                    l.t("Workspace", "Espace de travail"),
                    crate::text_box::TextEdit::singleline(&mut form.workspace),
                );
                field(
                    ui,
                    l.t("Token", "Jeton"),
                    crate::text_box::TextEdit::singleline(&mut form.token).password(true),
                );
                ui.add_space(4.0);
                ui.label(
                    RichText::new(l.t(
                        "An API token or an OIDC access token; kept in memory only.",
                        "Un jeton d'API ou un jeton d'accès OIDC ; gardé en mémoire uniquement.",
                    ))
                    .small()
                    .color(t.text_dim),
                );
                let ok = !form.url.trim().is_empty() && crate::remote::valid_workspace(form.workspace.trim());
                let primary = widgets::Primary {
                    label: l.t("Connect", "Se connecter"),
                    enabled: ok,
                    why: l.t(
                        "A server URL and a workspace name are needed",
                        "Il faut l'URL du serveur et le nom de l'espace de travail",
                    ),
                };
                let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
                go = footer.ok() || (ok && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                cancel |= footer.cancel.clicked();
            });
        if go && let Some(f) = self.connect.take() {
            self.open_server(Server {
                url: f.url.trim().to_string(),
                workspace: f.workspace.trim().to_string(),
                token: f.token.trim().to_string(),
            });
        } else if cancel {
            self.connect = None;
        }
    }

    // --- report ---------------------------------------------------------------------------

    /// The snapshot's pages: (name, label, hidden).
    pub fn page_names(&self) -> Vec<(String, String, bool)> {
        let Some(l) = &self.loaded else { return Vec::new() };
        l.snap
            .pointer("/report/pages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(1000)
            .map(|p| {
                let name = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                let label = p
                    .get("display_name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&name)
                    .chars()
                    .take(120)
                    .collect();
                let hidden = p.get("hidden").and_then(Value::as_bool).unwrap_or(false);
                (name, label, hidden)
            })
            .collect()
    }

    /// Whether `visual` of the page shown reads from right to left (the snapshot's `rtl`, or the
    /// Reading direction of one of BIcraft's visuals): what the keys and the tooltips call forward is
    /// then at the left.
    pub fn reads_rtl(&self, visual: &str) -> bool {
        let Some(snap) = self.loaded.as_ref().map(|l| &l.snap) else {
            return false;
        };
        let locale = snap.pointer("/ui/language").and_then(Value::as_str);
        snap.pointer(&format!("/report/pages/{}/visuals", self.active_page()))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|v| v.get("name").and_then(Value::as_str) == Some(visual))
            .is_some_and(|v| bicraft_render::direction::drawn_turned(v, locale.unwrap_or_default()))
    }

    /// Whether a report read from right to left is written turned for Power BI Desktop.
    fn turned_for_desktop(&self) -> bool {
        self.any_rtl()
            && self
                .loaded
                .as_ref()
                .and_then(|l| l.snap.pointer("/report/settings/turn_for_desktop"))
                == Some(&Value::Bool(true))
    }

    /// Whether a visual of the report does.
    fn any_rtl(&self) -> bool {
        self.rtl_visuals().next().is_some()
    }

    /// The visuals of the report that BIcraft's own setting reads from right to left.
    fn rtl_visuals(&self) -> impl Iterator<Item = &Value> {
        self.loaded
            .as_ref()
            .and_then(|l| l.snap.pointer("/report/pages")?.as_array())
            .into_iter()
            .flatten()
            .filter_map(|p| p.get("visuals")?.as_array())
            .flatten()
            .filter(|v| v.get("rtl") == Some(&Value::Bool(true)))
    }

    /// The index of the page shown: the reader's page (`report.active_page`), else the first.
    pub fn active_page(&self) -> usize {
        let Some(l) = &self.loaded else { return 0 };
        let active = l
            .snap
            .pointer("/report/active_page")
            .and_then(Value::as_str)
            .unwrap_or("");
        l.snap
            .pointer("/report/pages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(1000)
            .position(|p| p.get("name").and_then(Value::as_str).unwrap_or("") == active)
            .unwrap_or(0)
    }

    fn report(&mut self, ui: &mut egui::Ui) {
        let l = self.lang;
        let Some(loaded) = self.loaded.clone() else {
            if self.origin.is_some() {
                ui.centered_and_justified(|ui| ui.spinner());
            } else {
                empty(ui, l.t("Nothing open", "Rien d'ouvert"), "");
            }
            return;
        };
        let absent = |part: &str| loaded.snap.get(part).is_none_or(Value::is_null);
        if absent("report") && absent("model") {
            // a server workspace whose session has no file yet
            // (a browser's login cookie may not open a file of its own: G510)
            if self.chrome == crate::reading::Chrome::Viewer
                && !self.shell.ws_tabs
                && self.workspace().is_some()
            {
                crate::backstage::reader_files(self, ui);
                return;
            }
            empty(ui, l.t("Nothing open", "Rien d'ouvert"), "");
            if !self.chrome.reading() && self.workspace().is_some() {
                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    if widgets::primary(ui, l.t("Open a file…", "Ouvrir un fichier…"), true, "").clicked()
                    {
                        self.backstage = Some(Backstage::browse());
                        self.list_files();
                    }
                });
            }
            return;
        }
        if !loaded.snap.get("report").is_some_and(Value::is_object) {
            // a model-only file (.bim): the Model view is what it is for
            empty(
                ui,
                l.t("No report in this file", "Pas de rapport dans ce fichier"),
                l.t(
                    "Its model is in the Model view.",
                    "Son modèle est dans la vue Modèle.",
                ),
            );
            return;
        }
        let names = self.page_names();
        if names.is_empty() {
            let truncated = loaded.snap.pointer("/report/truncated").and_then(Value::as_bool) == Some(true);
            empty(
                ui,
                l.t("The report has no pages yet", "Le rapport n'a pas encore de page"),
                if truncated {
                    l.t(
                        "The page list was truncated.",
                        "La liste des pages a été tronquée.",
                    )
                } else {
                    ""
                },
            );
            return;
        }
        let page = self.active_page();
        // focus mode: the derived page (crate::focus), drawn and hit as the page, under a Back
        // to report bar; the canvas's helpers read it while the page is drawn
        // over a phone's whole screen, in the room its value and its drill icons leave
        let whole = crate::phone_visual::shown(self, ui.ctx());
        if whole {
            crate::phone_visual::around(self, ui);
        }
        let mut focused = crate::focus::loaded(self);
        if focused.is_some() && !whole {
            crate::focus::bar(self, ui);
            // its buttons change what is drawn in this very frame
            focused = crate::focus::loaded(self);
        }
        // the phone canvas (View › Mobile layout, or a narrow window): a derived page too
        // (crate::mobile)
        let phone = crate::mobile::loaded(self, ui.available_width());
        let focused = focused.or(phone.clone());
        let loaded = focused.clone().unwrap_or(loaded);
        // a resize in progress: the page laid out with the visuals at their outline (drawn only;
        // the canvas keeps working on the page itself)
        let now = ui.input(|i| i.time);
        let live = crate::canvas::live(self, now);
        if let Some(wait) = crate::canvas::live_behind(self, now) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        let pv = loaded
            .snap
            .pointer(&format!("/report/pages/{page}"))
            .unwrap_or(&Value::Null);
        let num = |k: &str, d: f64| {
            pv.get(k)
                .and_then(Value::as_f64)
                .filter(|x| x.is_finite() && *x > 0.0)
                .unwrap_or(d)
        };
        let (pw, ph) = (
            num("width", 1280.0).min(20_000.0) as f32,
            num("height", 720.0).min(20_000.0) as f32,
        );
        let avail = ui.available_size();
        let view = ui.available_rect_before_wrap();
        let mode = self
            .view_zoom
            .unwrap_or_else(|| ViewZoom::of_page(pv.get("display_option").and_then(Value::as_str)));
        let ppp = ui.ctx().pixels_per_point();
        // a click beside the page clears the selection, as one on the page's own background: the
        // next visual picked is a new one, not another type for the last one
        // (read from the pointer: a place that only clears is no control for a screen reader)
        let area = ui.available_rect_before_wrap();
        // (nor the scroll bars at its right and foot, which take a click close to them)
        let bar = ui.spacing().scroll.bar_width + ui.style().interaction.interact_radius;
        let area = area.with_max_x(area.max.x - bar).with_max_y(area.max.y - bar);
        let beside = ui
            .input(|i| {
                i.pointer
                    .primary_clicked()
                    .then(|| i.pointer.interact_pos())
                    .flatten()
            })
            .is_some_and(|p| {
                // the selection's handles stand a little out of the page
                area.contains(p)
                    && self.placed.is_some_and(|q| !q.rect.expand(12.0).contains(p))
                    && ui.ctx().layer_id_at(p) == Some(ui.layer_id())
            });
        if beside && focused.is_none() && self.cmd.visual.is_some() {
            crate::canvas::select(self, "", &[]);
        }
        let render_at = |this: &mut App, ui: &mut egui::Ui, zoom: f32| {
            let real = focused.as_ref().map(|f| this.loaded.replace(f.clone()));
            let size = Vec2::new(pw * zoom, ph * zoom);
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
            match &live {
                Some((l, view)) => this.draw_page_view(ui, l, page, rect, zoom * ppp, Some(*view)),
                None => this.draw_page(ui, &loaded, page, rect, zoom * ppp),
            }
            if crate::mobile::drawn(this) && !this.chrome.reading() {
                crate::mobile::bezel(ui, rect);
            }
            this.placed = Some(Placed { rect, zoom });
            // a drawing of something else stands in: the pointer and the controls laid over the page have
            // nothing to read on it
            let wanted = live.as_ref().map_or_else(|| this.view_now(), |l| l.1);
            let shown = this.shown.as_ref();
            let other = shown.is_some_and(|(k, _)| this.shows_other(k, page, wanted));
            this.stands_in = other;
            let aside = this.shown.take_if(|_| other);
            crate::flash::paint(this, ui, rect, zoom);
            crate::last_state::paint(this, ui, rect, zoom);
            this.page_input(ui, &resp, rect, zoom);
            crate::phone_filters::pills(this, ui, rect, zoom);
            crate::phone::fingers(this, ui, &resp, view, Vec2::new(pw, ph));
            crate::phone_visual::finger(this, ui, &resp, rect, zoom);
            crate::visual_table::show(this, ui, resp.id, rect, zoom);
            crate::point_keys::paint(this, ui, rect, zoom);
            crate::cell_select::paint(this, ui, rect, zoom);
            if real.is_none() {
                crate::rich::canvas(this, ui, &resp, rect, zoom);
                crate::empty_state::page(this, ui, rect);
            }
            if this.shown.is_none() {
                this.shown = aside;
            }
            if let Some(r) = real {
                this.loaded = r;
            }
        };
        crate::phone::begin(self, page, phone.is_some(), avail);
        if whole && focused.is_some() {
            crate::phone_visual::page(self, ui, |app, ui, zoom| render_at(app, ui, zoom));
        } else if crate::phone::places(self, ui.ctx()) {
            crate::phone::page(self, ui, Vec2::new(pw, ph), render_at);
        } else if phone.is_some() {
            // the phone canvas: portrait, scrolled down when its visuals go further
            // its rendered image kept within MAX_ZOOMED pixels high (the edited canvas is 3600)
            let zoom = crate::mobile::zoom(self, avail).min(MAX_ZOOMED / (ph * ppp).max(1.0));
            egui::ScrollArea::vertical()
                .id_salt("bicraft-page-phone")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(16.0);
                        render_at(self, ui, zoom);
                        ui.add_space(16.0);
                    });
                });
        } else if let Some(zoom) = match mode {
            ViewZoom::Actual => Some(1.0),
            // the slider's zoom, the page's image kept within MAX_ZOOMED pixels a side
            ViewZoom::Percent(p) => Some((f32::from(p) / 100.0).min(MAX_ZOOMED / pw.max(ph))),
            _ => None,
        } {
            egui::ScrollArea::both()
                .id_salt("bicraft-page-actual")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // centred while it fits, scrolled from its corner when it does not
                    let pad = ((avail.x - pw * zoom) / 2.0).max(16.0);
                    ui.add_space(16.0);
                    ui.horizontal(|ui| {
                        ui.add_space(pad);
                        render_at(self, ui, zoom);
                        ui.add_space(16.0);
                    });
                    ui.add_space(16.0);
                });
        } else if mode == ViewZoom::FitWidth {
            let zoom = ((avail.x - 40.0).max(50.0) / pw).clamp(0.05, 8.0);
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(16.0);
                    render_at(self, ui, zoom);
                    ui.add_space(16.0);
                });
            });
        } else {
            // a page that turns by itself has the whole window
            let edge = if self.playing() { 0.0 } else { 32.0 };
            let zoom = ((avail.x - edge).max(50.0) / pw)
                .min((avail.y - edge).max(50.0) / ph)
                .clamp(0.05, 8.0);
            ui.vertical_centered(|ui| {
                // Format › Canvas settings › Vertical alignment: Top puts the page at the top
                let top = pv.get("vertical_alignment").and_then(Value::as_str) == Some("top");
                let pad = if top {
                    edge / 2.0
                } else {
                    ((avail.y - ph * zoom) / 2.0).max(0.0)
                };
                ui.add_space(pad.min(avail.y));
                render_at(self, ui, zoom);
            });
        }
    }

    /// The texture of the page image on screen and the snapshot it was rendered from, when it is
    /// the page shown itself or a resize's live drawing of it (not a focus mode's or the phone
    /// layout's view of it).
    pub(crate) fn page_texture(&self) -> Option<(egui::TextureId, u64)> {
        let (k, t) = self.texture.as_ref()?;
        // a canvas resize's live drawing is the page itself, with the resized visuals elsewhere
        let live = crate::canvas::is_live_view(self, k.view);
        (k.page == self.active_page() && (k.view == 0 || live)).then(|| (t.id(), k.seq))
    }

    /// Draws page `page` into `rect`, rendered at `scale` device pixels per report pixel.
    /// The rendered image lands on whole device pixels at its own size ([`texel_rect`]): a page
    /// placed at a fractional pixel, or stretched by a pixel, is resampled and reads blurred.
    /// The colour the page shows behind `r` (screen points): the rendered page's pixels sampled
    /// just inside `r`'s corners, the most frequent one (the box's own fill, or the page's under a
    /// transparent box). `None` before a page is drawn.
    pub(crate) fn backdrop_at(&self, r: Rect) -> Option<Color32> {
        let placed = self.placed.as_ref()?;
        let img = self.shown.as_ref()?.1.as_ref().ok()?;
        let (w, h) = (img.width as usize, img.height as usize);
        if w == 0 || h == 0 || placed.rect.width() <= 0.0 || placed.rect.height() <= 0.0 {
            return None;
        }
        let (sx, sy) = (w as f32 / placed.rect.width(), h as f32 / placed.rect.height());
        let inset = 4.0_f32.min(r.width() / 4.0).min(r.height() / 4.0).max(0.0);
        let inner = r.shrink(inset);
        let mut seen: Vec<(Color32, u32)> = Vec::new();
        for p in [
            inner.left_top(),
            inner.right_top(),
            inner.left_bottom(),
            inner.right_bottom(),
        ] {
            let x = ((p.x - placed.rect.min.x) * sx).floor();
            let y = ((p.y - placed.rect.min.y) * sy).floor();
            if !(x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h) {
                continue;
            }
            let i = ((y as usize) * w + x as usize) * 4;
            let Some(px) = img.rgba.get(i..i + 4) else {
                continue;
            };
            let c = Color32::from_rgba_premultiplied(px[0], px[1], px[2], px[3]);
            match seen.iter_mut().find(|s| s.0 == c) {
                Some(s) => s.1 += 1,
                None => seen.push((c, 1)),
            }
        }
        seen.into_iter().max_by_key(|s| s.1).map(|s| s.0)
    }

    /// Tells the timing trace that another drawing of page `page` is shown, and how many of its
    /// visuals have their data.
    fn time_page(&mut self, loaded: &Loaded, page: usize) {
        let Some((key, Ok(_))) = &self.shown else { return };
        if self.timed_page == Some(*key) || key.seq != loaded.seq {
            return;
        }
        self.timed_page = Some(*key);
        let visuals = loaded.snap.pointer(&format!("/report/pages/{page}/visuals"));
        let bound: Vec<&Value> = visuals
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|v| v["fields"].as_array().is_some_and(|f| !f.is_empty()))
            .collect();
        let ready = bound.iter().filter(|v| !v["data"].is_null()).count();
        let kept = bound.iter().filter(|v| crate::last_state::kept(v)).count();
        timings::mark(&format!(
            "page shown, {ready} of {} visuals with their data, {kept} of an earlier session",
            bound.len()
        ));
    }

    /// The view the page is drawn as: the focus mode's or the phone layout's, 0 for the page itself.
    fn view_now(&self) -> u64 {
        crate::focus::view_key(self)
            .or_else(|| crate::mobile::view_key(self))
            .unwrap_or(0)
    }

    /// Whether the drawing `k` is of something else than page `page` as `view`: another page, or the page
    /// where a visual is enlarged or the phone layout is wanted, or the reverse. A resize's live drawing is
    /// the page itself.
    fn shows_other(&self, k: &Key, page: usize, view: u64) -> bool {
        let itself = |v: u64| v == 0 || crate::canvas::is_live_view(self, v);
        k.page != page || (k.view != view && !(itself(k.view) && itself(view)))
    }

    fn draw_page(&mut self, ui: &egui::Ui, loaded: &Loaded, page: usize, rect: Rect, scale: f32) {
        self.draw_page_view(ui, loaded, page, rect, scale, None);
    }

    /// [`App::draw_page`] as view `view` (a canvas resize's live drawing) instead of the focus
    /// mode's or the phone canvas's.
    fn draw_page_view(
        &mut self,
        ui: &egui::Ui,
        loaded: &Loaded,
        page: usize,
        rect: Rect,
        scale: f32,
        view: Option<u64>,
    ) {
        // DeckCraft's slide shadow under the page
        // (none where the page's ground goes on around it)
        if !(crate::phone_visual::shown(self, ui.ctx())
            || crate::mobile::drawn(self) && self.chrome.reading())
        {
            let shadow = Tokens::of(self.prefs.theme).shadow;
            ui.painter().rect_filled(
                rect.translate(Vec2::new(0.0, 1.5)).expand(1.0),
                CornerRadius::same(2),
                shadow,
            );
        }
        let view = view.unwrap_or_else(|| self.view_now());
        // a phone's page is one long picture: no higher than its graphics take
        let whole_scale = scale;
        let scale = if crate::phone::reads(self, ui.ctx()) {
            // (the picture's sides are rounded up)
            let side = ui.ctx().input(|i| i.max_texture_side).max(256) as f32 - 2.0;
            let longest = rect.size().max_elem() * ui.ctx().pixels_per_point();
            let least = if crate::phone_tiles::wanted(self, ui) {
                // small and whole first, then sharp piece by piece
                1.0 / ui.ctx().pixels_per_point()
            } else {
                1.0
            };
            scale * (side / longest.max(1.0)).min(least)
        } else {
            scale
        };
        // a page far larger than the window, where nothing else draws it: whole as the window would hold it, then
        // sharp where it is read
        let near = crate::near_part::base(
            self,
            ui,
            rect,
            rect.size() * ui.ctx().pixels_per_point() / whole_scale,
        );
        let scale = near.map_or(scale, |s| scale.min(s));
        let pointer = self.pointer.clone();
        // the tables' rows past the snapshot's: the windows the reader scrolled to (#35)
        let further = crate::visual_rows::update(self, page);
        let key = Key::new(loaded.seq, page, scale)
            .with_view(view)
            .with_contrast(self.prefs.report_contrast)
            .with_pointer(pointer.as_ref())
            .with_gantt(&self.gantt)
            .with_scroll(&self.scroll)
            .with_rows(&further)
            .with_today(crate::pages::reference_day(&loaded.snap).or_else(|| self.today_serial()))
            .with_faces(self.faces.generation())
            .with_parts(bicraft_parts::answered())
            .with_grid(crate::canvas::grid_under(
                self,
                scale / ui.ctx().pixels_per_point(),
            ));
        let gantt = self.gantt.clone();
        let scroll = self.scroll.clone();
        let now = ui.input(|i| i.time);
        let got = self.pages.as_mut().and_then(|p| {
            p.now = now;
            p.get_at(loaded, key, pointer.as_ref(), &gantt, &scroll, &further)
        });
        let whole = got.as_ref().is_some_and(|r| r.0 == key);
        let got = if whole {
            got
        } else if view == 0 && crate::canvas::keeps_live(self, page, key.seq) {
            None
        } else {
            // a resize's next drawing is being made: the last one drawn, even when it came too
            // late to be the one asked for
            got.or_else(|| {
                let live = |k: &Key| k.page == page && crate::canvas::is_live_view(self, k.view);
                let pages = self
                    .pages
                    .as_ref()
                    .filter(|_| crate::canvas::is_live_view(self, view));
                pages.and_then(|p| p.last_asked(live))
            })
        };
        if let Some(r) = got {
            self.shown = Some(r);
        }
        // a page being zoomed is drawn once it rests
        if let Some(wait) = self.pages.as_ref().and_then(Pages::easing) {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
        if whole && self.playing() {
            let next = crate::play::next_page(self).filter(|_| view == 0);
            let now = (key.seq, page, key.scale_milli);
            if crate::play::drawn(self, ui.ctx(), now, next)
                && let Some(next) = next
            {
                let further = crate::visual_rows::ahead(self, next);
                let then = Key { page: next, ..key }.with_pointer(None).with_rows(&further);
                let asked = self.pages.as_mut();
                if asked.is_some_and(|p| p.prepare(loaded, then, &gantt, &scroll, further)) {
                    crate::play::asked_ahead(self, key.seq, next, key.scale_milli);
                }
            }
        }
        // a map asked for its details while it was drawn: the next frame fetches them
        if bicraft_parts::wanted() {
            ui.ctx().request_repaint();
        }
        if timings::on() {
            self.time_page(loaded, page);
        }
        let Some((k, r)) = self.shown.clone() else {
            ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
            return;
        };
        // a phone goes from the page to a visual and back: neither stands in for the other, stretched
        if k.view != view && crate::phone::reads(self, ui.ctx()) {
            ui.painter()
                .rect_filled(rect, 0.0, crate::phone_visual::ground(self).0);
            return;
        }
        match r {
            Ok(img) => {
                if self.texture.as_ref().map(|t| t.0) != Some(k) {
                    match &mut self.texture {
                        Some((tk, t)) => {
                            let before = self.pages.as_ref().and_then(|p| p.picture(*tk));
                            crate::pages::show_in(t, before.as_deref(), &img);
                            *tk = k;
                        }
                        None => {
                            let ci = crate::pages::pixels_of(
                                &img,
                                [0, 0],
                                [img.width as usize, img.height as usize],
                            );
                            let t = ui.ctx().load_texture("bicraft-page", ci, TextureOptions::LINEAR);
                            self.texture = Some((k, t));
                        }
                    }
                }
                if let Some((_, t)) = &self.texture {
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    let at = if k == key && scale == whole_scale {
                        texel_rect(rect, [img.width, img.height], ui.ctx().pixels_per_point())
                    } else if self.shows_other(&k, page, view) {
                        let own = own_shape(rect, [img.width, img.height]);
                        if own != rect {
                            ui.painter().rect_filled(rect, 0.0, ground_of(&img));
                        }
                        own
                    } else {
                        rect
                    };
                    ui.painter().image(t.id(), at, uv, Color32::WHITE);
                }
                let tiles = crate::phone_tiles::wanted(self, ui);
                if near.is_none() {
                    self.near = crate::near_part::Near::default();
                }
                if k == key && (tiles || near.is_some()) {
                    let sharp = Key {
                        scale_milli: Key::new(key.seq, key.page, whole_scale).scale_milli,
                        ..key
                    }
                    .with_grid(crate::canvas::grid_under(
                        self,
                        whole_scale / ui.ctx().pixels_per_point(),
                    ));
                    let with = crate::phone_tiles::With {
                        gantt: &gantt,
                        scroll: &scroll,
                        further: &further,
                    };
                    if tiles {
                        let sharp = Key { pointer: 0, ..sharp };
                        crate::phone_tiles::draw(self, ui, loaded, sharp, rect, &with);
                    } else {
                        crate::near_part::draw(self, ui, loaded, sharp, rect, &with);
                    }
                }
                // a black page on the black high-contrast canvas: its edge outlined
                if self.prefs.theme == Brightness::HighContrast {
                    ui.painter().rect_stroke(
                        rect,
                        0.0,
                        egui::Stroke::new(1.0, Tokens::high_contrast().border),
                        egui::StrokeKind::Outside,
                    );
                }
            }
            Err(e) => {
                ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    e,
                    egui::FontId::proportional(14.0),
                    Color32::DARK_RED,
                );
            }
        }
    }

    /// The page shown and where on it (report pixels) a screen point is.
    pub(crate) fn page_at(&self, pos: Pos2) -> Option<(std::sync::Arc<bicraft_render::PageImage>, Pos2)> {
        let placed = self.placed?;
        let (_, Ok(img)) = self.shown.as_ref()? else {
            return None;
        };
        let at = (pos - placed.rect.min) / placed.zoom;
        Some((img.clone(), at.to_pos2()))
    }

    /// The hit under a screen point: report coordinates through the placement.
    pub(crate) fn hit_at_screen(&self, pos: Pos2) -> Option<bicraft_render::hits::Hit> {
        let placed = self.placed?;
        let (_, Ok(img)) = self.shown.as_ref()? else {
            return None;
        };
        let x = (pos.x - placed.rect.min.x) / placed.zoom;
        let y = (pos.y - placed.rect.min.y) / placed.zoom;
        img.hit_at(x, y)
            .filter(|h| h.visual != crate::focus::TABLE_VISUAL)
            .cloned()
    }

    /// Opens a hit map popup (`spec`) at screen point `at`.
    pub(crate) fn open_popup(&mut self, spec: Value, at: Pos2) {
        self.popup = Some(Popup::new(spec, at));
    }

    /// Opens popup `spec` at screen point `at` from the keyboard ([`Popup::keys`]).
    pub(crate) fn open_popup_from_keys(&mut self, spec: Value, at: Pos2) {
        self.popup = Some(Popup {
            keys: true,
            ..Popup::new(spec, at)
        });
    }

    /// A click at a report position (report pixels): what the viewer would do. Returns the
    /// action sent, if any.
    pub fn click_report(&mut self, x: f32, y: f32, ctrl: bool, screen: Pos2) -> Option<Value> {
        if self.shell.view_only {
            return None;
        }
        let (_, Ok(img)) = self.shown.as_ref()? else {
            return None;
        };
        // the data table of Show as a table takes its own clicks (crate::focus_table)
        let hit = img
            .hit_at(x, y)
            .filter(|h| h.visual != crate::focus::TABLE_VISUAL)
            .cloned()?;
        self.click_hit(&hit, ctrl, screen)
    }

    /// [`App::click_report`] on the region `hit`, at screen point `screen`.
    fn click_hit(&mut self, hit: &bicraft_render::hits::Hit, ctrl: bool, screen: Pos2) -> Option<Value> {
        match &hit.action {
            HitAction::Send { .. } => {
                let a = hit.action_for(ctrl)?;
                // editing: a button acts on Ctrl+click only (Desktop's editing view); a plain
                // click selects it
                if crate::rich::click_needs_ctrl(self, &a, ctrl) {
                    self.popup = None;
                    return None;
                }
                self.popup = None;
                // a header that sorts: the report's own sort while it is edited, as the Sort menu's
                if a.get("action").and_then(Value::as_str) == Some("sort")
                    && !self.reads_only()
                    && let Some(c) = crate::registry::find("visual.set_sort")
                {
                    let mut p = a.clone();
                    if let Some(o) = p.as_object_mut() {
                        o.shift_remove("action");
                    }
                    crate::ribbon::send(self, c, p);
                    return Some(a);
                }
                self.interact(a.clone());
                Some(a)
            }
            // (the list of a visual of a page left since the press has nowhere to open)
            HitAction::Popup(_) if crate::press::page_left(self) => None,
            // the Filter button over a table: the Filters pane, on that table
            HitAction::Popup(spec) if spec.get("kind").and_then(Value::as_str) == Some("filters") => {
                let of = |k: &str| spec.get(k).and_then(Value::as_str).map(str::to_string);
                if crate::panes::filters_offered(self)
                    && let (Some(page), Some(visual)) = (of("page"), of("visual"))
                {
                    self.cmd.visual = Some(crate::ribbon::VisualSel { page, visual });
                    crate::panes::open_pane(self, crate::panes::Pane::Filters);
                }
                None
            }
            HitAction::Popup(spec) => {
                let (x, y, w, h) = hit.shape.bounds();
                let over = self
                    .placed
                    .filter(|_| spec.get("in_place") == Some(&Value::Bool(true)));
                let over = over.map(|p| {
                    Rect::from_min_size(p.rect.min + Vec2::new(x, y) * p.zoom, Vec2::new(w, h) * p.zoom)
                });
                self.popup = Some(Popup {
                    over,
                    ..Popup::new(spec.clone(), screen)
                });
                None
            }
            // a matrix row header: a click selects its member (the right click opens its menu)
            HitAction::Menu(m) if m.get("select").is_some_and(Value::is_object) => {
                self.popup = None;
                let mut a = m.get("select").cloned()?;
                a["ctrl"] = Value::Bool(ctrl);
                self.interact(a.clone());
                Some(a)
            }
            HitAction::None | HitAction::Menu(_) => {
                self.popup = None;
                // a mark of an event with a link opens it, as a button does
                if let HitAction::Menu(m) = &hit.action
                    && let Some(url) = crate::point_keys::event_link(m).filter(|u| !u.is_empty())
                {
                    let a = json!({"action": crate::point_keys::OPEN_LINK, "url": url});
                    if !crate::rich::click_needs_ctrl(self, &a, ctrl) {
                        self.interact(a.clone());
                        return Some(a);
                    }
                }
                None
            }
        }
    }

    /// The page of a viewer that takes no click ([`crate::shell::Shell::view_only`]): the visuals
    /// for the keyboard and screen readers, the scroll bars (the window's own view state) and the
    /// tooltips; nothing that looks clickable.
    fn page_shown(&mut self, ui: &egui::Ui, resp: &egui::Response, rect: Rect, zoom: f32) {
        crate::keyboard::canvas_page(self, resp);
        if !crate::focus::active(self) && !crate::mobile::drawn(self) {
            crate::visual_focus::draw(self, ui, rect, zoom);
        }
        let on_bar = crate::gantt_ui::controls(self, ui, rect, zoom);
        let on_bar = crate::visual_scroll::controls(self, ui, rect, zoom) || on_bar;
        let on_bar = crate::map_moves::controls(self, ui, rect, zoom) || on_bar;
        if !on_bar
            && let Some(p) = resp.hover_pos()
            && let Some((img, at)) = self.page_at(p)
            && let Some(h) = crate::data_tip::read(&img, at)
        {
            crate::data_tip::guide(ui, rect, zoom, h.stop);
            crate::data_tip::show_hover(self, ui, &h, p);
        }
    }

    fn page_input(&mut self, ui: &egui::Ui, resp: &egui::Response, rect: Rect, zoom: f32) {
        if crate::play::unattended(self, ui.ctx()) {
            self.pointer = None;
            crate::keyboard::canvas_page(self, resp);
            if !crate::mobile::drawn(self) {
                crate::visual_focus::draw(self, ui, rect, zoom);
            }
            return;
        }
        if self.shell.view_only {
            self.page_shown(ui, resp, rect, zoom);
            return;
        }
        // the cells selected on a table or matrix: dropped when its data changes (G190)
        crate::cell_select::frame(self);
        crate::menus::on_page(self, ui, resp, rect, zoom);
        // a visual whose zones are laid out by hand takes the page's pointer (zones_ui.rs)
        if crate::zones_ui::controls(self, ui, rect, zoom) {
            return;
        }
        // drill icons over the hovered visual, report-page tooltips (drill.rs)
        let on_icon = crate::drill::header(self, ui, rect, zoom);
        // a matrix's +/- buttons as labelled widgets (the accessibility tree), clickable
        let on_icon = crate::drill::expand_buttons(self, ui, rect, zoom) || on_icon;
        // a decomposition tree's "+", remove crosses and scroll arrows, likewise (G34)
        let on_icon = crate::decomp_ui::buttons(self, ui, rect, zoom) || on_icon;
        // a what-if parameter's single-value slider as a slider widget (value_slider.rs)
        let on_icon = crate::value_slider::overlay(self, ui, rect, zoom) || on_icon;
        // paused visual queries: each waiting visual's pending-changes strip (optimize_ui.rs)
        let on_icon = crate::optimize_ui::pending_strips(self, ui, rect, zoom) || on_icon;
        // query reduction's Apply button on each slicer
        let on_icon = crate::optimize_ui::slicer_apply(self, ui, rect, zoom) || on_icon;
        // a Gantt's expand/collapse icons, scroll bar and time line zoom (G99)
        let on_icon = crate::gantt_ui::controls(self, ui, rect, zoom) || on_icon;
        // a slicer's items as check boxes or radio buttons, walked from the keyboard (G173)
        crate::slicer_items::controls(self, ui, rect, zoom);
        // the scroll bar of a table, matrix or multi-row card: thumb, track and wheel (#35)
        let on_icon = crate::visual_scroll::controls(self, ui, rect, zoom) || on_icon;
        // a BIcraft Map moved and brought nearer by the wheel, a drag, two fingers, its buttons
        let on_icon = crate::map_moves::controls(self, ui, rect, zoom) || on_icon;
        // the headers and rows of a visual shown as a table (G46)
        let on_icon = crate::focus_table::controls(self, ui, rect, zoom) || on_icon;
        let hovered = resp
            .hover_pos()
            .and_then(|p| self.hit_at_screen(p))
            .filter(|_| !on_icon);
        // paused: no report-page tooltip (it would need its queries), and a waiting visual
        // shows no tooltip at all
        let paused = crate::optimize_ui::paused(self);
        // the tooltips read more than what is right under the pointer: a line chart's nearest
        // category, a small mark close by (G332); clicks do not
        let read_at = resp
            .hover_pos()
            .filter(|_| !on_icon)
            .and_then(|p| Some((p, self.page_at(p)?)));
        let read = read_at
            .as_ref()
            .and_then(|(p, (img, at))| Some((*p, crate::data_tip::read(img, *at)?)));
        let page_tip =
            !paused && crate::drill::tooltip(self, ui, resp, read.as_ref().and_then(|(_, h)| h.hit));
        if let Some((p, h)) = &read
            && !crate::optimize_ui::visual_pending(self, h.visual)
        {
            crate::data_tip::guide(ui, rect, zoom, h.stop);
            // (a phone says it over the drawing, clear of the finger)
            if !page_tip && !crate::phone_visual::shown(self, ui.ctx()) {
                crate::data_tip::show_hover(self, ui, h, *p);
            }
        }
        // a button, shape or navigator button under the pointer is drawn in its hover or press
        // state (Desktop's button states); the page is drawn again when that changes
        let pressed = ui.input(|i| i.pointer.primary_down());
        let at = resp
            .hover_pos()
            .map(|p| Pos2::new((p.x - rect.min.x) / zoom, (p.y - rect.min.y) / zoom));
        let pointer = crate::rich::pointer_state(self, at, hovered.as_ref(), pressed);
        if pointer != self.pointer {
            self.pointer = pointer;
            ui.ctx().request_repaint();
        }
        if let Some(h) = hovered {
            // a region that only carries a right-click menu or the app's controls is not a link
            if matches!(h.action, HitAction::Send { .. } | HitAction::Popup(_)) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        if resp.clicked()
            && !on_icon
            && let Some(pos) = resp.interact_pointer_pos()
        {
            // a click outside the visual in spotlight ends it (and does nothing else)
            if let Some((_, lit)) = crate::focus::spotlight(self)
                && crate::press::clicked_hit(self, pos).is_none_or(|h| h.visual != lit)
            {
                crate::focus::end_spotlight(self);
                return;
            }
            // a finger that stopped the page is no tap on what was under it
            if crate::phone::stopped(self) {
                return;
            }
            if crate::phone_visual::tapped(self, ui.ctx(), pos) {
                return;
            }
            let ctrl = ui.input(|i| i.modifiers.command || i.modifiers.ctrl);
            // a table's or matrix's cell joins the cell selection; Shift+click only extends it
            let shift = ui.input(|i| i.modifiers.shift);
            if crate::cell_select::click(self, pos, ctrl, shift) {
                return;
            }
            if crate::phone::tapped(self, ui.ctx(), pos) {
                return;
            }
            if let Some(hit) = crate::press::clicked_hit(self, pos) {
                self.click_hit(&hit, ctrl, pos);
            }
        }
    }

    fn popup_ui(&mut self, ctx: &egui::Context) {
        let l = self.lang;
        // the sort menu of a table, whose entries the visual's own menu has
        let sorts = self.popup.as_mut().and_then(|p| {
            let sort = p.spec.get("kind").and_then(Value::as_str) == Some("sort");
            let visual = p.spec.get("visual").and_then(Value::as_str).filter(|_| sort)?;
            Some((visual.to_string(), p.at, std::mem::take(&mut p.fresh)))
        });
        if let Some((visual, at, fresh)) = sorts {
            if !crate::focus::sort_popup(self, ctx, &visual, at, fresh) {
                self.popup = None;
            }
            return;
        }
        crate::phone::listed(self);
        // (in a window as narrow as a phone: a sheet at its foot, for a thumb)
        let sheet = crate::phone::reads(self, ctx);
        // a dropdown slicer's list is a group named after the slicer (G173)
        let slicer_name = self.popup.as_ref().and_then(|p| {
            let v = p.spec.get("visual").and_then(Value::as_str)?;
            crate::visual_focus::label_of(self, v)
        });
        // a dropdown slicer's list: its items as the page drawn last gives them (the windows of
        // values read since it opened), and what the app reads of the slicer
        let dropdown = self.popup.as_ref().and_then(|p| {
            (p.spec.get("kind").and_then(Value::as_str) == Some("dropdown"))
                .then(|| p.spec.get("visual").and_then(Value::as_str).map(str::to_string))
                .flatten()
        });
        let drawn_spec = dropdown.as_deref().and_then(|v| {
            let (_, Ok(img)) = self.shown.as_ref()? else {
                return None;
            };
            img.hits.iter().find_map(|h| match &h.action {
                HitAction::Popup(s)
                    if h.visual == v && s.get("kind").and_then(Value::as_str) == Some("dropdown") =>
                {
                    Some(s.clone())
                }
                _ => None,
            })
        });
        let further = dropdown.as_deref().is_some_and(|v| self.rows.reads_further(v));
        let rtl = dropdown.as_deref().is_some_and(|v| self.reads_rtl(v));
        let held_search = dropdown
            .as_deref()
            .and_then(|v| self.rows.held_search(v))
            .map(str::to_string);
        let refused = dropdown.as_deref().and_then(|v| {
            let search = self.popup.as_ref().map_or("", |p| p.search.trim());
            self.rows.refused_for(v, search).map(str::to_string)
        });
        let Some(p) = &mut self.popup else { return };
        if let Some(s) = drawn_spec
            && s != p.spec
        {
            p.spec = s;
        }
        let mut scrolled: Option<usize> = None;
        let mut send: Option<Value> = None;
        let mut close = false;
        let single = p.spec.get("single").and_then(Value::as_bool).unwrap_or(false);
        // (a finger has no Ctrl: each value of a sheet is on or off by itself)
        let ctrl = sheet || ctx.input(|i| i.modifiers.command || i.modifiers.ctrl);
        let fresh_now = p.fresh;
        let at = if sheet {
            crate::phone::sheet(ctx)
        } else {
            let margin = egui::Frame::popup(&ctx.global_style()).inner_margin.left_top();
            let under = p.at + Vec2::new(0.0, 8.0);
            egui::Area::new(egui::Id::unique("bicraft-popup"))
                .fixed_pos(p.over.map_or(under, |o| o.min - margin))
                .order(egui::Order::Foreground)
        };
        let area = at.show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                if sheet {
                    crate::phone::thumbs(ui);
                    ui.set_width(ui.available_width());
                    let name = slicer_name.clone().unwrap_or_default();
                    let (clear, shut) = crate::phone::sheet_title(ui, l, &name);
                    if clear {
                        send = Some(p.action("slicer_clear", json!({})));
                    }
                    close |= shut;
                }
                let kind = p
                    .spec
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                match kind.as_str() {
                    "dropdown" => {
                        // single select: radio buttons
                        let group = egui::UiBuilder::new()
                            .accessibility_role(if single {
                                egui::accesskit::Role::RadioGroup
                            } else {
                                egui::accesskit::Role::Group
                            })
                            .accessibility_label(slicer_name.clone().unwrap_or_default());
                        let reads = crate::slicer_dropdown::Reads {
                            further,
                            held_search: held_search.as_deref(),
                            refused: refused.as_deref(),
                            rtl,
                        };
                        let done = crate::slicer_dropdown::list(ui, p, group, &reads, ctrl, l);
                        send = done.send;
                        scrolled = done.scrolled;
                        // opened from the keyboard: the first item takes the focus
                        if p.keys
                            && fresh_now
                            && let Some(r) = done.first
                        {
                            r.request_focus();
                        }
                    }
                    "range" => {
                        let is_date = p.spec.get("is_date").and_then(Value::as_bool).unwrap_or(false);
                        let hint = if is_date { "YYYY-MM-DD" } else { "" };
                        ui.horizontal(|ui| {
                            ui.add(
                                crate::text_box::TextEdit::singleline(&mut p.from)
                                    .desired_width(110.0)
                                    .hint_text(hint),
                            )
                            .accessible_name(l.t("From", "De##start of a range"));
                            ui.add(
                                crate::text_box::TextEdit::singleline(&mut p.to)
                                    .desired_width(110.0)
                                    .hint_text(hint),
                            )
                            .accessible_name(l.t("To", "À##end of a range"));
                        });
                        ui.horizontal(|ui| {
                            if ui.button(l.t("Apply", "Appliquer")).clicked() {
                                send = Some(p.range_action());
                            }
                            if ui.button(l.t("Clear", "Effacer")).clicked() {
                                send = Some(p.action("slicer_clear", json!({})));
                            }
                        });
                    }
                    "relative" => {
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("bicraft-rel-range")
                                .selected_text(crate::outline::range(l, &p.range))
                                .show_ui(ui, |ui| {
                                    for r in RANGES {
                                        let said = crate::outline::range(l, r);
                                        ui.selectable_value(&mut p.range, r.to_string(), said);
                                    }
                                })
                                .response
                                .accessible_name(l.t("Before or after today", "Avant ou après aujourd'hui"));
                            ui.add(
                                crate::text_box::TextEdit::singleline(&mut p.duration).desired_width(40.0),
                            )
                            .accessible_name(l.t("How many", "Combien"));
                            egui::ComboBox::from_id_salt("bicraft-rel-period")
                                .selected_text(crate::outline::period(l, &p.period))
                                .show_ui(ui, |ui| {
                                    for r in PERIODS {
                                        let said = crate::outline::period(l, r);
                                        ui.selectable_value(&mut p.period, r.to_string(), said);
                                    }
                                })
                                .response
                                .accessible_name(l.t("Unit of time", "Unité de temps"));
                        });
                        ui.horizontal(|ui| {
                            if ui.button(l.t("Apply", "Appliquer")).clicked() {
                                send = Some(p.relative_action());
                            }
                            if ui.button(l.t("Clear", "Effacer")).clicked() {
                                send = Some(p.action("slicer_clear", json!({})));
                            }
                        });
                    }
                    "text" => {
                        let r = ui
                            .add(crate::text_box::TextEdit::singleline(&mut p.text).char_limit(1000))
                            .accessible_name(l.t("Text to find", "Texte à rechercher"));
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.horizontal(|ui| {
                            if ui.button(l.t("Apply", "Appliquer")).clicked() || enter {
                                send = Some(p.action("slicer_text", json!({"text": p.text})));
                            }
                            if ui.button(l.t("Clear", "Effacer")).clicked() {
                                send = Some(p.action("slicer_text", json!({"text": ""})));
                            }
                        });
                    }
                    "decomp_expand" => {
                        send = crate::decomp_ui::popup(ui, &p.spec, fresh_now, l);
                        // Escape closes it, as a menu
                        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            close = true;
                        }
                    }
                    _ => close = true,
                }
            });
        });
        // a click elsewhere closes it, as in the viewer
        let fresh = std::mem::replace(&mut p.fresh, false);
        if !fresh && area.response.clicked_elsewhere() && send.is_none() {
            let on_page = ctx.input(|i| i.pointer.any_pressed());
            if on_page {
                close = true;
            }
        }
        // the list scrolled past the values held: the slicer's windows follow it
        if let (Some(v), Some(first)) = (dropdown, scrolled)
            && self.scroll.get(&v) != Some(&first)
        {
            self.scroll.insert(v, first);
        }
        if let Some(a) = send {
            // a sheet stays for the next value: it is closed by its button, or a tap beside it
            let did = a.get("action").and_then(Value::as_str);
            // (an item opened or closed chooses nothing: the list stays to choose in it)
            let opened = did == Some("slicer_open");
            let stays = sheet && did == Some("slicer_toggle");
            if !opened && (!stays || single) {
                self.popup = None;
            }
            self.interact(a);
        } else if close {
            self.popup = None;
        }
    }

    // --- model and validation ------------------------------------------------------------

    fn model(&mut self, ui: &mut egui::Ui) {
        self.model_view.menu_states = crate::menus::model_states(self);
        // the diagram's drags and the Properties pane edit through `diagram.move` and `*.set`
        self.model_view.editable = crate::ribbon::state(self, "diagram.move").is_ok();
        self.model_view.ways = Some(crate::empty_state::ways(self));
        self.model_view.changed = self.cmd.flash.tables(ui.ctx());
        self.model_view.ui(ui, self.loaded.as_ref(), self.lang);
        if let Some(id) = self.model_view.start.take() {
            crate::ribbon::invoke(self, id, json!({}));
        }
        let wanted = self
            .loaded
            .as_ref()
            .and_then(|l| self.model_view.databases_wanted(&l.snap));
        if let Some(revision) = wanted {
            // one read for each revision; the names already shown stay until its answer
            let kept = self.model_view.databases.take().map(|d| d.1).unwrap_or_default();
            self.model_view.databases = Some((revision, kept));
            let call = Call {
                id: "sources.list",
                params: json!({}),
            };
            if crate::ribbon::state(self, call.id).is_ok() {
                self.run(call, Then::Databases(revision));
            }
        }
        // its Data and Properties panes (drawn in that order) are sections of their own (Ctrl+F6)
        for (i, r) in std::mem::take(&mut self.model_view.panes).into_iter().enumerate() {
            let pane = if i == 0 {
                crate::keyboard::Region::Data
            } else {
                crate::keyboard::Region::Properties
            };
            crate::keyboard::pane(self, ui, pane, r);
        }
        let run = self.model_view.run.take();
        self.explorer_run(run);
        // a failed move: the card goes back
        if self.error.is_some() {
            self.model_view.drop_moved();
        }
        let (form, picked) = (self.model_view.form.take(), self.model_view.picked.take());
        self.explorer_form(form, picked);
        if let Some(x) = self.model_view.extra.take() {
            crate::object_menus::run_extra(self, x);
        }
    }

    /// A Model explorer gesture's or a property's command, with all its values: sent as it is
    /// (the Model view, and the DAX query view's Model tab).
    pub(crate) fn explorer_run(&mut self, run: Option<(&'static str, Value)>) {
        if let Some((id, p)) = run
            && let Some(c) = crate::registry::find(id)
        {
            match crate::ribbon::state(self, id) {
                Ok(()) => {
                    self.error = None;
                    // a DirectQuery table switched to Import asks first, as in Desktop
                    if !crate::storage_ui::intercept(self, id, &p) {
                        crate::ribbon::send(self, c, p);
                    }
                }
                Err(why) => {
                    self.status = format!("{}: {why}", c.text(self.lang));
                    self.model_view.drop_moved();
                }
            }
        }
    }

    /// A Model explorer command's form, or a model object's menu item: its command, with the
    /// object as parameters (the Model view, and the DAX query view's Model tab).
    pub(crate) fn explorer_form(
        &mut self,
        form: Option<(&'static str, Value)>,
        picked: Option<(&'static str, Value)>,
    ) {
        if let Some((id, p)) = form {
            // a double click on a relationship line opens the Edit relationship window
            if id == "relationship.set" {
                crate::relationships_dialog::edit(self, &p);
            } else {
                crate::form::open(self, id, p);
            }
        }
        if let Some((id, picked)) = picked
            && let Some(c) = crate::registry::find(id)
        {
            // a function's quick query goes to the DAX query view, run
            if c.id == crate::dax_query_tools::QUICK {
                self.show_tab(Tab::Query);
                crate::dax_query::adopt(self);
                crate::dax_query_tools::query_command(self, crate::dax_query_tools::QUICK, picked);
                return;
            }
            // Hide, Mark as date table, New column, Edit query, a relationship's Properties
            if crate::object_menus::owns(c.id, &picked) {
                crate::object_menus::run(self, c.id, picked);
                return;
            }
            let mut p = crate::ribbon::prefill(self, c, None);
            // the object picked in the item's submenu (a hierarchy, a query, a role…)
            if let (Some(p), Some(o)) = (p.as_object_mut(), picked.as_object()) {
                p.extend(o.clone());
            }
            crate::ribbon::invoke(self, id, p);
        }
    }
}

/// An issue or diagnostic as one line: severity, message, then what it is about.
pub(crate) fn issue_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(o) => {
            let s = |k: &str| o.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            let mut parts = Vec::new();
            if !s("severity").is_empty() {
                parts.push(format!("[{}]", s("severity")));
            }
            parts.push(s("message"));
            for k in ["page", "visual", "table", "object", "code"] {
                if !s(k).is_empty() {
                    parts.push(format!("({k}: {})", s(k)));
                }
            }
            parts.join(" ")
        }
        other => other.to_string(),
    }
}

/// The viewer's empty state: a semibold title and a muted line, centred.
pub fn empty(ui: &mut egui::Ui, title: &str, sub: &str) {
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() / 3.0).clamp(0.0, 240.0));
        ui.label(RichText::new(title).font(crate::fonts::semibold_px(16.0)));
        if !sub.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(sub).weak());
        }
    });
}

/// `msg` about the file at `path`, naming it once: prefixed with `path: ` unless the message
/// already contains it (the engine's open errors do).
pub fn with_path(path: &str, msg: &str) -> String {
    if path.is_empty() || msg.contains(path) {
        msg.to_string()
    } else {
        format!("{path}: {msg}")
    }
}

/// At most `n` characters, with an ellipsis.
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

/// The largest place in `rect` with the shape of a picture of `px` pixels, at its middle; `rect` itself
/// when that is its shape, but for the pixels a side is rounded to.
fn own_shape(rect: Rect, px: [u32; 2]) -> Rect {
    let size = Vec2::new(px[0].max(1) as f32, px[1].max(1) as f32);
    let (x, y) = (rect.width() / size.x, rect.height() / size.y);
    if (x / y - 1.0).abs() < 0.02 {
        return rect;
    }
    Rect::from_center_size(rect.center(), size * x.min(y))
}

/// The colour at the corner of a page's picture: the page's own.
fn ground_of(img: &bicraft_render::PageImage) -> Color32 {
    match img.rgba.first_chunk::<4>() {
        Some([r, g, b, a]) => Color32::from_rgba_premultiplied(*r, *g, *b, *a),
        None => Color32::WHITE,
    }
}

/// Where an image of `px` device pixels drawn for `rect` goes so that each of its pixels covers
/// exactly one device pixel: the top-left corner on the pixel grid nearest `rect`'s, and the
/// image's own size. Linear filtering then samples texel centres and the page stays sharp.
pub(crate) fn texel_rect(rect: Rect, px: [u32; 2], ppp: f32) -> Rect {
    let ppp = if ppp.is_finite() && ppp > 0.0 { ppp } else { 1.0 };
    if !rect.min.x.is_finite() || !rect.min.y.is_finite() || px[0] == 0 || px[1] == 0 {
        return rect;
    }
    let min = pos2((rect.min.x * ppp).round() / ppp, (rect.min.y * ppp).round() / ppp);
    Rect::from_min_size(min, Vec2::new(px[0] as f32 / ppp, px[1] as f32 / ppp))
}

#[cfg(test)]
mod texel_rect_tests {
    use super::*;

    #[test]
    fn a_page_lands_on_whole_device_pixels_at_its_own_size() {
        // a page fitted at a fractional position, rendered 1313 x 739 pixels, at 1.25 px/pt
        let rect = Rect::from_min_size(pos2(148.3, 216.7), Vec2::new(1050.1, 591.4));
        let r = texel_rect(rect, [1313, 739], 1.25);
        for v in [r.min.x, r.min.y, r.width(), r.height()] {
            let d = v * 1.25;
            assert!((d - d.round()).abs() < 1e-3, "{v} is not on the pixel grid");
        }
        assert!((r.width() * 1.25 - 1313.0).abs() < 1e-3);
        assert!((r.min.x - rect.min.x).abs() <= 0.5 / 1.25 + 1e-4);
        // nonsense in: the rect is kept
        assert_eq!(texel_rect(rect, [0, 10], 1.0), rect);
        assert_eq!(texel_rect(rect, [10, 10], f32::NAN).width(), 10.0);
    }
}
