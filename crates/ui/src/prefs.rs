//! The app's preferences: recent files (with the date they were last opened, pinned or not) and
//! servers (URL and workspace; never a token), the user's privacy levels of data sources (set again
//! in each local session, never in a file; [`PrivacyLevel`]), and the UI preferences (light or dark,
//! ribbon collapsed, the tab shown). Where they are kept is the shell's
//! ([`crate::shell::PrefsStore`]): the desktop keeps a settings file
//! (`apps/bicraft-desktop/src/prefs.rs`), the browser keeps the UI preferences only ([`ui_only`],
//! in `localStorage`; docs/dev/interface.md, "Browser storage"), its recent list holding workspace ids and
//! workspace-relative file names only, never a path of the server's disk or a URL. A missing or
//! damaged store is an empty one.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::logo::Logo;
use crate::remote::{safe_relative, valid_workspace};
use crate::theme::Brightness;

/// Recent files kept.
pub const MAX_RECENT: usize = 50;
/// Recent servers kept.
pub const MAX_SERVERS: usize = 10;

/// The keys of the UI preferences: the only ones a browser keeps (`recent` there holds
/// workspace-relative names only, see [`ui_only`]).
pub const UI_KEYS: [&str; 20] = [
    "theme",
    "logo",
    "ribbon",
    "tab",
    "recent",
    "commands",
    "data_source",
    "autosave",
    "panes",
    "snap",
    "gridlines",
    "lock",
    "guides",
    "phone",
    "detect_types",
    "format_dax",
    "language",
    "developer",
    "query_editor",
    "play",
];

/// Privacy levels kept (as many as a session keeps).
pub const MAX_PRIVACY: usize = 1000;

/// The privacy level the user set for a data source (`source.privacy` as it answered: the kind,
/// the normalized source and the level). The desktop keeps them in its settings and sets them
/// again in each local session; a browser keeps none.
/// The kinds a privacy level is kept under: the engine's `source.privacy` kinds
/// (`bicraft_engine::PRIVACY_KINDS`, which a test compares with this list).
pub(crate) const PRIVACY_KINDS: [&str; 42] = [
    "web",
    "sqlserver",
    "postgresql",
    "mysql",
    "mariadb",
    "vertica",
    "datavirtuality",
    "db2",
    "informix",
    "saphana",
    "clickhouse",
    "kusto",
    "analysisservices",
    "atscale",
    "azurestorage",
    "cosmosdb",
    "resourcegraph",
    "costmanagement",
    "synapse",
    "activedirectory",
    "amazons3",
    "amazonathena",
    "deltasharing",
    "fhir",
    "exasol",
    "netezza",
    "oracle",
    "bigquery",
    "googlesheets",
    "googleanalytics",
    "smartsheet",
    "salesforce",
    "starburst",
    "opensearch",
    "elasticsearch",
    "spark",
    "impala",
    "hivellap",
    "azurehivellap",
    "snowflake",
    "databricks",
    "file",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrivacyLevel {
    pub kind: String,
    pub source: String,
    pub level: String,
}

impl PrivacyLevel {
    const LEVELS: [&'static str; 4] = ["none", "public", "organizational", "private"];

    fn from_json(v: &Value) -> Option<PrivacyLevel> {
        let kind = v.get("kind")?.as_str()?;
        let source = v.get("source")?.as_str()?;
        let level = v.get("level")?.as_str()?;
        (PRIVACY_KINDS.contains(&kind)
            && Self::LEVELS.contains(&level)
            && !source.trim().is_empty()
            && source.len() <= 8 * 1024
            && !source.chars().any(char::is_control))
        .then(|| PrivacyLevel {
            kind: kind.to_string(),
            source: source.to_string(),
            level: level.to_string(),
        })
    }

    fn to_json(&self) -> Value {
        json!({"kind": self.kind, "source": self.source, "level": self.level})
    }

    /// The `source.privacy` parameters that set it again.
    pub fn params(&self) -> Value {
        self.to_json()
    }
}

/// Most reports whose permission is kept, and most sources of each.
const MAX_ALLOWED: usize = 200;
const MAX_ALLOWED_SOURCES: usize = 200;

/// What the user allowed a report to read at each refresh without being asked again (`crate::data_age`): its sources
/// at their addresses, and the folder of its files. On this computer only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Allowed {
    /// The report's path.
    pub report: String,
    pub connectors: Vec<String>,
    /// (kind, address), without what may hold a secret ([`Allowed::address`]).
    pub sources: Vec<(String, String)>,
    pub folder: Option<String>,
}

impl Allowed {
    /// `source` as it is kept: without its query, its fragment and its user name, where a key or a password may be.
    pub fn address(source: &str) -> String {
        let Some((scheme, rest)) = source.split_once("://") else {
            return source.to_string();
        };
        let rest = rest.split(['?', '#']).next().unwrap_or_default();
        let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
        let host = host.rsplit('@').next().unwrap_or_default();
        format!("{scheme}://{host}{path}")
    }

    fn from_json(v: &Value) -> Option<Allowed> {
        let short = |v: &Value| {
            v.as_str()
                .filter(|t| !t.is_empty() && t.len() <= 8 * 1024)
                .map(str::to_string)
        };
        let list = |k: &str| v.get(k).and_then(Value::as_array).into_iter().flatten();
        Some(Allowed {
            report: v.get("report").and_then(short)?,
            connectors: list("connectors")
                .take(MAX_ALLOWED_SOURCES)
                .filter_map(short)
                .collect(),
            sources: list("sources")
                .take(MAX_ALLOWED_SOURCES)
                .filter_map(|s| Some((short(s.get("kind")?)?, short(s.get("source")?)?)))
                .collect(),
            folder: v.get("folder").and_then(short),
        })
    }

    fn to_json(&self) -> Value {
        let sources = self.sources.iter().map(|(k, s)| json!({"kind": k, "source": s}));
        json!({"report": self.report, "connectors": self.connectors, "sources": sources.collect::<Vec<_>>(),
               "folder": self.folder})
    }
}

/// Recent commands kept (the command palette lists them first).
pub const MAX_RECENT_COMMANDS: usize = 12;

/// Bounds and defaults of the autosave delay, in seconds.
pub const AUTOSAVE_MIN_SECS: u32 = 5;
pub const AUTOSAVE_MAX_SECS: u32 = 3600;
pub const AUTOSAVE_EVERY_SECS: u32 = 300;
pub const AUTOSAVE_IDLE_SECS: u32 = 30;

/// "Save automatically" (docs/dev/recovery.md, "Autosave"): off (the default), every N seconds while
/// there are unsaved edits, or N seconds after the last edit. PBIP projects only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Autosave {
    #[default]
    Off,
    Every(u32),
    Idle(u32),
}

impl Autosave {
    fn from_json(v: Option<&Value>) -> Autosave {
        let Some(v) = v else { return Autosave::Off };
        let secs = v
            .get("secs")
            .and_then(Value::as_u64)
            .and_then(|s| u32::try_from(s).ok())
            .map(|s| s.clamp(AUTOSAVE_MIN_SECS, AUTOSAVE_MAX_SECS));
        match v.get("mode").and_then(Value::as_str) {
            Some("interval") => Autosave::Every(secs.unwrap_or(AUTOSAVE_EVERY_SECS)),
            Some("idle") => Autosave::Idle(secs.unwrap_or(AUTOSAVE_IDLE_SECS)),
            _ => Autosave::Off,
        }
    }

    fn to_json(self) -> Value {
        match self {
            Autosave::Off => json!({"mode": "off"}),
            Autosave::Every(s) => json!({"mode": "interval", "secs": s}),
            Autosave::Idle(s) => json!({"mode": "idle", "secs": s}),
        }
    }
}

/// The tabs a preference may name.
pub const TABS: [&str; 3] = ["report", "model", "validation"];

/// A recent file: a path on the desktop, or a workspace-relative name with its workspace in the
/// browser (or on a server the desktop connects to).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recent {
    /// The file's path as text (nothing is read from disk to list it).
    pub path: String,
    /// The server workspace the file belongs to, when it is a workspace file.
    pub ws: Option<String>,
    /// When it was last opened, in seconds since 1970 (0: unknown).
    pub opened: u64,
    pub pinned: bool,
}

impl Recent {
    fn from_json(v: &Value) -> Option<Recent> {
        // the format before 2026-11-04: a bare path
        if let Some(s) = v.as_str() {
            return (!s.is_empty() && s.len() < 4096).then(|| Recent {
                path: s.to_string(),
                ..Recent::default()
            });
        }
        let path = v.get("path")?.as_str()?;
        if path.is_empty() || path.len() >= 4096 {
            return None;
        }
        let ws = match v.get("ws").and_then(Value::as_str) {
            Some(w) if valid_workspace(w) && safe_relative(path) => Some(w.to_string()),
            Some(_) => return None,
            None => None,
        };
        Some(Recent {
            path: path.to_string(),
            ws,
            opened: v.get("opened").and_then(Value::as_u64).unwrap_or(0),
            pinned: v.get("pinned").and_then(Value::as_bool).unwrap_or(false),
        })
    }

    fn to_json(&self) -> Value {
        let mut v = json!({"path": self.path, "opened": self.opened, "pinned": self.pinned});
        if let (Some(ws), Some(o)) = (&self.ws, v.as_object_mut()) {
            o.insert("ws".into(), json!(ws));
        }
        v
    }

    fn same(&self, o: &Recent) -> bool {
        self.path == o.path && self.ws == o.ws
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Prefs {
    /// Pinned files first, then the others, most recently opened first.
    pub recent: Vec<Recent>,
    /// (URL, workspace)
    pub servers: Vec<(String, String)>,
    /// Light (the default), dark or high contrast.
    pub theme: Brightness,
    /// The style the logo is drawn in, here and on the window's icon.
    pub logo: Logo,
    /// The report pages are drawn with the high-contrast palette (View › High-contrast
    /// colours): a view option, the files are never changed.
    pub report_contrast: bool,
    /// The ribbon card is hidden (the tab row stays).
    pub ribbon_collapsed: bool,
    /// The tab shown at start (`report`, `model`, `validation`; empty: the Report tab).
    pub tab: String,
    /// The commands run last from the palette or a form, most recent first (command ids).
    pub commands: Vec<String>,
    /// The source Get data read last, where it opens next (its English name; empty: none yet).
    pub data_source: String,
    /// Save PBIP projects automatically (off by default).
    pub autosave: Autosave,
    /// The tag of the interface's language; empty: the system's.
    pub language: String,
    /// The Report view's task panes: open or collapsed, and their widths.
    pub panes: PanePrefs,
    /// The canvas shows its grid (View › Gridlines, `crate::canvas`).
    pub show_gridlines: bool,
    /// Moved and resized visuals snap to the canvas grid (View › Snap to grid).
    pub snap_grid: bool,
    /// Smart guides are off (View › Smart guides): moved and resized visuals no longer snap to
    /// the other visuals' and the page's edges and centres, and no guide is drawn.
    pub hide_guides: bool,
    /// Visuals cannot be moved or resized on the canvas (View › Lock objects); selecting them,
    /// the menus and the panes still work.
    pub lock_objects: bool,
    /// A page with a mobile layout is read on its phone canvas in a narrow window (View ›
    /// Phone layout when narrow, `crate::mobile`).
    pub mobile_narrow: bool,
    /// Get data does not detect column types and headers of files and web data
    /// (`source.navigate {detect_types: false}`; off by default, File › Options and settings ›
    /// Data load).
    pub no_type_detection: bool,
    /// The formula bar lays each formula out as it is saved (its Format DAX button's menu, File › Options and
    /// settings › Options, Report settings; off by default).
    pub format_on_commit: bool,
    /// Command ids and the revision number show in the title row, the status bar and the
    /// tooltips (File › Options and settings › Options, Diagnostics; off by default).
    pub developer: bool,
    /// The Power Query editor's View switches: its panes, its font, its marks.
    pub pq_look: crate::pq_columns::Look,
    /// How long each page stays and the pages left out when the pages turn by themselves.
    pub play: crate::play::Choice,
    /// The user's privacy levels of data sources, in the order set (desktop only).
    pub privacy: Vec<PrivacyLevel>,
    /// What each report may read at a refresh without asking, the last allowed first (desktop only).
    pub allowed: Vec<Allowed>,
    /// The settings read that this version does not know, by their names: another version's, written back as they
    /// were read.
    pub others: serde_json::Map<String, Value>,
}

/// The Report view's right panes (Build and Data, `crate::panes`): open or collapsed, and how
/// wide (points, kept within [`PANE_WIDTHS`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanePrefs {
    pub data: bool,
    pub data_width: f32,
    pub build: bool,
    pub build_width: f32,
    /// The Filters pane (left of Build). Until the person opens or closes it, it starts closed
    /// in a window narrower than [`FILTERS_FROM_WIDTH`] (`crate::panes`).
    pub filters: bool,
    /// The person opened or closed the Filters pane: [`PanePrefs::filters`] is theirs.
    pub filters_chosen: bool,
    pub filters_width: f32,
    /// The Selection pane (right of every other pane; closed until asked for).
    pub selection: bool,
    pub selection_width: f32,
    /// The Bookmarks pane (next to the Selection pane; closed until asked for).
    pub bookmarks: bool,
    pub bookmarks_width: f32,
    /// The Sync slicers pane (left of the Bookmarks pane; closed until asked for).
    pub sync: bool,
    pub sync_width: f32,
}

/// The narrowest window that shows the Filters pane before the person chose: not one of 1366 × 768,
/// where the page would be drawn at 40 %.
pub const FILTERS_FROM_WIDTH: f32 = 1400.0;

/// The widths a pane may have.
pub const PANE_WIDTHS: std::ops::RangeInclusive<f32> = 180.0..=520.0;

/// `w` within [`PANE_WIDTHS`].
pub fn pane_width(w: f32) -> f32 {
    w.clamp(*PANE_WIDTHS.start(), *PANE_WIDTHS.end())
}

impl Default for PanePrefs {
    fn default() -> Self {
        PanePrefs {
            data: true,
            data_width: 250.0,
            build: true,
            build_width: 250.0,
            filters: true,
            filters_chosen: false,
            filters_width: 230.0,
            selection: false,
            selection_width: 230.0,
            bookmarks: false,
            bookmarks_width: 230.0,
            sync: false,
            sync_width: 230.0,
        }
    }
}

impl PanePrefs {
    /// The person opens or closes the Filters pane: kept as their choice.
    pub(crate) fn choose_filters(&mut self, open: bool) {
        self.filters = open;
        self.filters_chosen = true;
    }

    fn from_json(v: Option<&Value>) -> PanePrefs {
        let d = PanePrefs::default();
        let Some(v) = v.filter(|v| v.is_object()) else {
            return d;
        };
        let open = |k: &str, d: bool| match v.get(k).and_then(Value::as_str) {
            Some("open") => true,
            Some("collapsed") => false,
            _ => d,
        };
        let width = |k: &str, d: f32| {
            v.get(k)
                .and_then(Value::as_f64)
                .map(|w| w as f32)
                .filter(|w| w.is_finite())
                .map_or(d, pane_width)
        };
        PanePrefs {
            data: open("data", d.data),
            data_width: width("data_width", d.data_width),
            build: open("build", d.build),
            build_width: width("build_width", d.build_width),
            filters: open("filters", d.filters),
            // "open" alone was always written, chosen or not: only "collapsed" says a choice
            filters_chosen: v.get("filters_chosen").and_then(Value::as_bool) == Some(true)
                || v.get("filters").and_then(Value::as_str) == Some("collapsed"),
            filters_width: width("filters_width", d.filters_width),
            selection: open("selection", d.selection),
            selection_width: width("selection_width", d.selection_width),
            bookmarks: open("bookmarks", d.bookmarks),
            bookmarks_width: width("bookmarks_width", d.bookmarks_width),
            sync: open("sync", d.sync),
            sync_width: width("sync_width", d.sync_width),
        }
    }

    fn to_json(self) -> Value {
        let open = |b: bool| if b { "open" } else { "collapsed" };
        json!({
            "data": open(self.data),
            "data_width": self.data_width.round(),
            "build": open(self.build),
            "build_width": self.build_width.round(),
            "filters": open(self.filters),
            "filters_chosen": self.filters_chosen,
            "filters_width": self.filters_width.round(),
            "selection": open(self.selection),
            "selection_width": self.selection_width.round(),
            "bookmarks": open(self.bookmarks),
            "bookmarks_width": self.bookmarks_width.round(),
            "sync": open(self.sync),
            "sync_width": self.sync_width.round(),
        })
    }
}

/// The UI preferences of `v` only (theme, ribbon, tab, canvas options, and the recent workspace files),
/// with valid values: what a browser may keep. Paths of a disk, servers, tokens and anything else
/// are dropped.
pub fn ui_only(v: &Value) -> Value {
    let p = Prefs::from_json(v);
    let recent: Vec<Value> = p
        .recent
        .iter()
        .filter(|r| r.ws.is_some())
        .map(Recent::to_json)
        .collect();
    json!({
        "theme": p.theme.name(),
        "logo": p.logo.name(),
        "ribbon": if p.ribbon_collapsed { "collapsed" } else { "open" },
        "tab": p.tab,
        "recent": recent,
        "commands": p.commands,
        "data_source": p.data_source,
        "autosave": p.autosave.to_json(),
        "panes": p.panes.to_json(),
        "snap": if p.snap_grid { "grid" } else { "guides" },
        "gridlines": p.show_gridlines,
        "lock": p.lock_objects,
        "guides": if p.hide_guides { "off" } else { "on" },
        "phone": if p.mobile_narrow { "narrow" } else { "off" },
        "detect_types": !p.no_type_detection,
        "format_dax": p.format_on_commit,
        "language": p.language,
        "developer": p.developer,
        "query_editor": p.pq_look.to_json(),
        "play": p.play.to_json(),
    })
}

/// Most bytes of the settings of other versions kept.
const MAX_OTHERS: usize = 64 << 10;
/// How deep a setting of another version is looked for inside those known.
const OTHERS_DEPTH: usize = 4;

/// The members of `read` that `known`, what this version writes for it, has not, inside the ones it has too.
fn not_known(read: &Value, known: &Value) -> serde_json::Map<String, Value> {
    fn of(read: &Value, known: &Value, depth: usize) -> serde_json::Map<String, Value> {
        let (Some(read), Some(known)) = (read.as_object(), known.as_object()) else {
            return serde_json::Map::new();
        };
        let mut out = serde_json::Map::new();
        for (k, v) in read {
            match known.get(k) {
                None => {
                    out.insert(k.clone(), v.clone());
                }
                Some(known) if depth > 0 => {
                    let inside = of(v, known, depth.saturating_sub(1));
                    if !inside.is_empty() {
                        out.insert(k.clone(), Value::Object(inside));
                    }
                }
                Some(_) => {}
            }
        }
        out
    }
    let out = of(read, known, OTHERS_DEPTH);
    match serde_json::to_string(&out).is_ok_and(|t| t.len() <= MAX_OTHERS) {
        true => out,
        false => serde_json::Map::new(),
    }
}

/// Puts the members [`not_known`] found back into `into`; what `into` has stays.
fn put_back(into: &mut Value, others: &serde_json::Map<String, Value>) {
    let Some(into) = into.as_object_mut() else { return };
    for (k, v) in others {
        match (into.get_mut(k), v) {
            (None, v) => {
                into.insert(k.clone(), v.clone());
            }
            (Some(known), Value::Object(inside)) => put_back(known, inside),
            _ => {}
        }
    }
}

impl Prefs {
    pub fn from_json(v: &Value) -> Prefs {
        let recent = v
            .get("recent")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(MAX_RECENT * 4)
            .filter_map(Recent::from_json)
            .take(MAX_RECENT)
            .collect();
        let servers = v
            .get("servers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|s| {
                let url = s.get("url")?.as_str()?;
                let ws = s.get("workspace")?.as_str()?;
                (url.len() < 2048 && ws.len() < 256).then(|| (url.to_string(), ws.to_string()))
            })
            .take(MAX_SERVERS)
            .collect();
        let mut prefs = Prefs {
            recent,
            servers,
            theme: Brightness::from_name(v.get("theme").and_then(Value::as_str).unwrap_or("")),
            // (one this version does not know: the main one)
            logo: v
                .get("logo")
                .and_then(Value::as_str)
                .and_then(Logo::find)
                .unwrap_or_default(),
            report_contrast: v.get("report_contrast").and_then(Value::as_bool) == Some(true),
            ribbon_collapsed: v.get("ribbon").and_then(Value::as_str) == Some("collapsed"),
            tab: v
                .get("tab")
                .and_then(Value::as_str)
                .filter(|t| TABS.contains(t))
                .unwrap_or("")
                .to_string(),
            data_source: v
                .get("data_source")
                .and_then(Value::as_str)
                .filter(|s| crate::get_data::Source::named(s).is_some())
                .unwrap_or("")
                .to_string(),
            commands: v
                .get("commands")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|id| command_id(id))
                .take(MAX_RECENT_COMMANDS)
                .map(str::to_string)
                .collect(),
            autosave: Autosave::from_json(v.get("autosave")),
            panes: PanePrefs::from_json(v.get("panes")),
            show_gridlines: v.get("gridlines").and_then(Value::as_bool) == Some(true),
            snap_grid: v.get("snap").and_then(Value::as_str) == Some("grid"),
            lock_objects: v.get("lock").and_then(Value::as_bool) == Some(true),
            hide_guides: v.get("guides").and_then(Value::as_str) == Some("off"),
            mobile_narrow: v.get("phone").and_then(Value::as_str) == Some("narrow"),
            language: v
                .get("language")
                .and_then(Value::as_str)
                .filter(|t| t.len() <= 40)
                .unwrap_or("")
                .to_string(),
            no_type_detection: v.get("detect_types").and_then(Value::as_bool) == Some(false),
            format_on_commit: v.get("format_dax").and_then(Value::as_bool) == Some(true),
            developer: v.get("developer").and_then(Value::as_bool) == Some(true),
            pq_look: crate::pq_columns::Look::from_json(v.get("query_editor")),
            play: crate::play::Choice::from_json(v.get("play")),
            privacy: v
                .get("privacy")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(MAX_PRIVACY)
                .filter_map(PrivacyLevel::from_json)
                .collect(),
            allowed: v
                .get("allowed")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .take(MAX_ALLOWED)
                .filter_map(Allowed::from_json)
                .collect(),
            others: serde_json::Map::new(),
        };
        prefs.others = not_known(v, &prefs.known());
        prefs
    }

    pub fn to_json(&self) -> Value {
        let mut out = self.known();
        put_back(&mut out, &self.others);
        out
    }

    /// The settings this version knows.
    fn known(&self) -> Value {
        json!({
            "recent": self.recent.iter().map(Recent::to_json).collect::<Vec<_>>(),
            "servers": self.servers.iter().map(|(u, w)| json!({"url": u, "workspace": w})).collect::<Vec<_>>(),
            "theme": self.theme.name(),
            "logo": self.logo.name(),
            "report_contrast": self.report_contrast,
            "ribbon": if self.ribbon_collapsed { "collapsed" } else { "open" },
            "tab": self.tab,
            "commands": self.commands,
            "data_source": self.data_source,
            "autosave": self.autosave.to_json(),
            "panes": self.panes.to_json(),
            "snap": if self.snap_grid { "grid" } else { "guides" },
            "gridlines": self.show_gridlines,
            "lock": self.lock_objects,
            "guides": if self.hide_guides { "off" } else { "on" },
            "phone": if self.mobile_narrow { "narrow" } else { "off" },
            "detect_types": !self.no_type_detection,
            "format_dax": self.format_on_commit,
            "language": self.language,
            "developer": self.developer,
            "query_editor": self.pq_look.to_json(),
            "play": self.play.to_json(),
            "privacy": self.privacy.iter().map(PrivacyLevel::to_json).collect::<Vec<_>>(),
            "allowed": self.allowed.iter().map(Allowed::to_json).collect::<Vec<_>>(),
        })
    }

    /// Takes in what `source.privacy` answered: the source's level set, changed or cleared.
    /// False when the answer names no source (nothing changed).
    pub fn set_privacy(&mut self, answer: &Value) -> bool {
        let (Some(kind), Some(source)) = (
            answer.get("kind").and_then(Value::as_str),
            answer.get("source").and_then(Value::as_str),
        ) else {
            return false;
        };
        self.privacy.retain(|l| !(l.kind == kind && l.source == source));
        if let Some(l) = PrivacyLevel::from_json(answer)
            && self.privacy.len() < MAX_PRIVACY
        {
            self.privacy.push(l);
        }
        true
    }

    /// Keeps what `a`'s report may read, in the stead of what was kept for it.
    pub fn allow(&mut self, a: Allowed) {
        self.allowed.retain(|x| x.report != a.report);
        self.allowed.insert(0, a);
        self.allowed.truncate(MAX_ALLOWED);
    }

    /// Puts command `id` first in the recent commands.
    pub fn add_command(&mut self, id: &str) {
        if !command_id(id) {
            return;
        }
        self.commands.retain(|c| c != id);
        self.commands.insert(0, id.to_string());
        self.commands.truncate(MAX_RECENT_COMMANDS);
    }

    /// Puts a file first in the recent files (after the pinned ones; a pinned file stays pinned
    /// and goes first).
    fn touch(&mut self, entry: Recent) {
        let pinned = self.recent.iter().any(|r| r.same(&entry) && r.pinned);
        self.recent.retain(|r| !r.same(&entry));
        let at = if pinned {
            0
        } else {
            self.recent.iter().take_while(|r| r.pinned).count()
        };
        let at = at.min(self.recent.len());
        self.recent.insert(at, Recent { pinned, ..entry });
        self.recent.truncate(MAX_RECENT);
    }

    /// Puts `path` first in the recent files, opened at `now` (seconds since 1970).
    pub fn add_recent(&mut self, path: &Path, now: u64) {
        self.touch(Recent {
            path: path.display().to_string(),
            ws: None,
            opened: now,
            pinned: false,
        });
    }

    /// Puts the workspace file `rel` of workspace `ws` first in the recent files (ignored unless
    /// both are valid: a browser keeps nothing else).
    pub fn add_ws_recent(&mut self, ws: &str, rel: &str, now: u64) {
        if valid_workspace(ws) && safe_relative(rel) {
            self.touch(Recent {
                path: rel.to_string(),
                ws: Some(ws.to_string()),
                opened: now,
                pinned: false,
            });
        }
    }

    /// Removes a recent file ("Remove from Recent"); the file itself is not touched.
    pub fn remove_recent(&mut self, r: &Recent) {
        self.recent.retain(|x| !x.same(r));
    }

    /// Pins or unpins a recent file: pinned files come first.
    pub fn toggle_pin(&mut self, r: &Recent) {
        if let Some(x) = self.recent.iter_mut().find(|x| x.same(r)) {
            x.pinned = !x.pinned;
        }
        // stable: pinned first, each group keeps its order
        let (mut a, b): (Vec<Recent>, Vec<Recent>) = self.recent.drain(..).partition(|x| x.pinned);
        a.extend(b);
        self.recent = a;
    }

    /// The recent desktop paths (not workspace files).
    pub fn recent_paths(&self) -> Vec<PathBuf> {
        self.recent
            .iter()
            .filter(|r| r.ws.is_none())
            .map(|r| PathBuf::from(&r.path))
            .collect()
    }

    /// Puts a server first in the recent servers.
    pub fn add_server(&mut self, url: &str, workspace: &str) {
        self.servers.retain(|(u, w)| !(u == url && w == workspace));
        self.servers.insert(0, (url.to_string(), workspace.to_string()));
        self.servers.truncate(MAX_SERVERS);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The privacy kinds the desktop keeps and the window sends are the engine's: a kind missing
    /// here was sent as `file` (Amazon S3's rows, 2026-12-16) and its level never kept.
    #[test]
    fn privacy_kinds_are_the_engines_and_each_row_keeps_its_kind() {
        assert_eq!(PRIVACY_KINDS, bicraft_engine::PRIVACY_KINDS);
        for kind in PRIVACY_KINDS {
            assert_eq!(crate::source_settings::command_kind(kind), kind);
        }
        assert_eq!(crate::source_settings::command_kind("folder"), "file");
    }

    /// The settings files the released versions wrote, each option away from its default: all that
    /// is in them is read, and written back as it was.
    #[test]
    fn settings_of_older_versions_are_kept() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/tests/vectors/older-versions");
        let mut read = 0;
        for e in std::fs::read_dir(root).unwrap().flatten() {
            let Ok(bytes) = std::fs::read(e.path().join("desktop.json")) else {
                continue;
            };
            let then: Value = serde_json::from_slice(&bytes).unwrap();
            let now = Prefs::from_json(&then).known();
            for (k, v) in then.as_object().unwrap() {
                match (v.as_object(), &now[k]) {
                    (Some(o), now) => {
                        for (part, v) in o {
                            assert_eq!(&now[part], v, "{} {k}.{part}", e.path().display());
                        }
                    }
                    (None, now) => assert_eq!(now, v, "{} {k}", e.path().display()),
                }
            }
            read += 1;
        }
        assert!(read > 0);
    }

    /// What a later version, or an older one, wrote and this one does not know is written back as it was; a value
    /// this version knows follows the window.
    #[test]
    fn settings_of_another_version_are_written_back() {
        let then = json!({"theme": "dark", "comet": {"tail": [1, "b"]}, "gridlines": true,
            "panes": {"data": "open", "orbit": 3}, "query_editor": {"monospaced": true, "ruler": "cm"}});
        let mut p = Prefs::from_json(&then);
        p.show_gridlines = false;
        let now = p.to_json();
        assert_eq!(now["comet"], then["comet"]);
        assert_eq!(
            (&now["panes"]["orbit"], &now["query_editor"]["ruler"]),
            (&json!(3), &json!("cm"))
        );
        assert_eq!(now["gridlines"], false);
        assert_eq!(Prefs::from_json(&now), p);
        // what is known is not kept twice, and not without a limit
        assert!(!p.others.contains_key("theme") && !p.others.contains_key("gridlines"));
        let long = json!({"long": "x".repeat(MAX_OTHERS)});
        assert!(Prefs::from_json(&long).others.is_empty());
    }

    #[test]
    fn round_trip_and_damaged_values() {
        let mut p = Prefs::default();
        for i in 0..60 {
            p.add_recent(Path::new(&format!("f{i}.pbix")), i);
        }
        p.add_recent(Path::new("f15.pbix"), 99);
        assert_eq!(p.recent.len(), MAX_RECENT);
        assert_eq!((p.recent[0].path.as_str(), p.recent[0].opened), ("f15.pbix", 99));
        let second = p.recent[1].clone();
        p.toggle_pin(&second);
        assert!(p.recent[0].pinned && p.recent[0].path == second.path);
        p.add_recent(Path::new("new.pbix"), 100);
        assert_eq!(p.recent[1].path, "new.pbix", "after the pinned one");
        p.add_recent(Path::new(&second.path), 101);
        assert!(p.recent[0].pinned && p.recent[0].opened == 101, "stays pinned");
        p.remove_recent(&second);
        assert!(!p.recent.iter().any(|r| r.path == second.path));
        p.add_server("https://h", "a");
        p.show_gridlines = true;
        p.snap_grid = true;
        p.lock_objects = true;
        p.hide_guides = true;
        p.mobile_narrow = true;
        p.developer = true;
        p.pq_look.whitespace = true;
        p.pq_look.formula_bar = false;
        assert_eq!(Prefs::from_json(&p.to_json()), p);
        assert!(!p.to_json().to_string().contains("token"));
        assert_eq!(
            Prefs::from_json(&json!({"recent": 3, "servers": [{"url": 1}]})),
            Prefs::default()
        );
        // the format before 2026-11-04: bare paths
        let old = Prefs::from_json(&json!({"recent": ["a.pbix", "", 5, {"path": 3}]}));
        assert_eq!(old.recent_paths(), vec![PathBuf::from("a.pbix")]);
        // workspace entries with an unsafe name or workspace are dropped
        let ws = Prefs::from_json(
            &json!({"recent": [{"path": "../x", "ws": "a"}, {"path": "x.pbix", "ws": "../a"}]}),
        );
        assert!(ws.recent.is_empty());
        let mut w = Prefs::default();
        w.add_ws_recent("sales", "Sales.pbip", 5);
        w.add_ws_recent("sales", "C:/x.pbix", 5);
        assert_eq!(w.recent.len(), 1);
        assert_eq!(Prefs::from_json(&w.to_json()), w);
    }
}

#[cfg(test)]
mod ui_tests {
    use super::*;

    #[test]
    fn ui_preferences_round_trip_and_default_to_light() {
        assert_eq!(Prefs::default().theme, Brightness::Light);
        let p = Prefs {
            theme: Brightness::Dark,
            logo: Logo::Paper,
            ribbon_collapsed: true,
            tab: "model".into(),
            show_gridlines: true,
            ..Prefs::default()
        };
        assert_eq!(Prefs::from_json(&p.to_json()), p);
        // a browser keeps the logo too
        assert_eq!(Prefs::from_json(&ui_only(&p.to_json())).logo, Logo::Paper);
        for bad in [
            json!({"theme": "purple", "tab": "x", "ribbon": 3, "logo": "of-a-later-version"}),
            json!(null),
            json!([1]),
        ] {
            let q = Prefs::from_json(&bad);
            assert_eq!(
                (q.theme, q.logo, q.ribbon_collapsed, q.tab.as_str()),
                (Brightness::Light, Logo::Modern, false, "")
            );
        }
    }

    /// What a browser keeps: the UI keys only and workspace-relative recent names, never a path
    /// of a disk, a server or a token.
    #[test]
    fn ui_only_drops_everything_else() {
        let mut p = Prefs {
            theme: Brightness::Dark,
            ..Prefs::default()
        };
        p.add_recent(Path::new(r"C:\secret\Sales.pbix"), 1);
        p.add_ws_recent("ws1", "reports/Shop.pbip", 2);
        p.add_server("https://bi.example.com", "sales");
        let mut v = p.to_json();
        if let Some(o) = v.as_object_mut() {
            o.insert("token".into(), json!("abc"));
        }
        let kept = ui_only(&v);
        let keys: Vec<&String> = kept.as_object().map(|o| o.keys().collect()).unwrap_or_default();
        assert!(keys.iter().all(|k| UI_KEYS.contains(&k.as_str())), "{keys:?}");
        let s = kept.to_string();
        for leak in ["secret", "Sales", "example", "sales", "abc"] {
            assert!(!s.contains(leak), "{s}");
        }
        assert_eq!(kept["theme"], "dark");
        let back = Prefs::from_json(&kept);
        assert_eq!(back.theme, Brightness::Dark);
        assert_eq!(back.recent.len(), 1);
        assert_eq!(back.recent[0].path, "reports/Shop.pbip");
    }
}

/// What a recent command id may look like: dotted lower-case words (`measure.add`), at most 64
/// bytes.
fn command_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.contains('.')
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_')
}

#[cfg(test)]
mod command_tests {
    use super::*;

    #[test]
    fn recent_commands_are_kept_most_recent_first() {
        let mut p = Prefs::default();
        for i in 0..20 {
            p.add_command(&format!("a.c{i}"));
        }
        p.add_command("a.c5");
        p.add_command("not an id");
        p.add_command("https://x.y/z");
        assert_eq!(p.commands.len(), MAX_RECENT_COMMANDS);
        assert_eq!(p.commands[0], "a.c5");
        assert_eq!(Prefs::from_json(&p.to_json()), p);
        assert_eq!(Prefs::from_json(&ui_only(&p.to_json())).commands, p.commands);
        let bad = Prefs::from_json(&json!({"commands": ["ok.id", 3, "../x", "UPPER.x"]}));
        assert_eq!(bad.commands, vec!["ok.id".to_string()]);
    }
}

#[cfg(test)]
mod privacy_tests {
    use super::*;

    /// The permissions kept hold no key or password an address may carry, and never leave the computer.
    #[test]
    fn a_permission_kept_holds_no_secret_and_stays_here() {
        let kept = |s: &str| Allowed::address(s);
        assert_eq!(
            kept("https://me:pw@h.example:80/a@b?key=1#x"),
            "https://h.example:80/a@b"
        );
        assert_eq!(kept("https://h.example?key=1"), "https://h.example");
        assert_eq!(kept("srv;db"), "srv;db");
        let mut p = Prefs::default();
        let a = Allowed {
            report: "C:/r.pbix".into(),
            connectors: vec!["web".into()],
            sources: vec![("web".into(), "https://h.example".into())],
            folder: Some("C:/data".into()),
        };
        p.allow(a.clone());
        p.allow(a);
        assert_eq!(p.allowed.len(), 1);
        assert_eq!(Prefs::from_json(&p.to_json()).allowed, p.allowed);
        assert!(Prefs::from_json(&ui_only(&p.to_json())).allowed.is_empty());
    }

    /// The levels `source.privacy` answers are kept, changed and cleared, survive the settings
    /// file, and never reach a browser's storage.
    #[test]
    fn privacy_levels_are_kept_for_the_desktop_only() {
        let mut p = Prefs::default();
        assert!(p.set_privacy(&json!({"kind": "web", "source": "https://a.example", "level": "public"})));
        p.set_privacy(&json!({"kind": "file", "source": "C:/data", "level": "private"}));
        p.set_privacy(&json!({"kind": "web", "source": "https://a.example", "level": "organizational"}));
        assert_eq!(p.privacy.len(), 2);
        assert_eq!(p.privacy[1].level, "organizational");
        p.set_privacy(&json!({"kind": "file", "source": "C:/data", "level": null, "cleared": true}));
        assert_eq!(p.privacy.len(), 1);
        assert!(!p.set_privacy(&json!({"level": "public"})));
        assert_eq!(Prefs::from_json(&p.to_json()), p);
        assert!(Prefs::from_json(&ui_only(&p.to_json())).privacy.is_empty());
        let bad = Prefs::from_json(&json!({"privacy": [
            {"kind": "web", "source": "x", "level": "secret"},
            {"kind": "bogus", "source": "x", "level": "public"},
            {"kind": "web", "source": "a
        b", "level": "public"},
            3,
        ]}));
        assert!(bad.privacy.is_empty());
    }
}

#[cfg(test)]
mod pane_tests {
    use super::*;

    /// The panes' state round-trips (the browser keeps it too); widths are kept within the
    /// allowed range; damaged values give the defaults.
    #[test]
    fn pane_state_and_widths_are_kept() {
        let mut p = Prefs::default();
        assert!(p.panes.data && p.panes.build, "both panes open by default");
        p.panes = PanePrefs {
            data: false,
            data_width: 300.0,
            build: true,
            build_width: 222.0,
            filters: false,
            filters_chosen: true,
            filters_width: 300.0,
            selection: true,
            selection_width: 300.0,
            bookmarks: true,
            bookmarks_width: 300.0,
            sync: true,
            sync_width: 300.0,
        };
        assert_eq!(Prefs::from_json(&p.to_json()).panes, p.panes);
        assert_eq!(Prefs::from_json(&ui_only(&p.to_json())).panes, p.panes);
        let wide = Prefs::from_json(&json!({"panes": {"data_width": 1e9, "build_width": -4}}));
        assert_eq!(wide.panes.data_width, *PANE_WIDTHS.end());
        assert_eq!(wide.panes.build_width, *PANE_WIDTHS.start());
        for bad in [
            json!({"panes": 3}),
            json!({"panes": {"data": 1, "data_width": "x", "build": "maybe"}}),
            json!({"panes": null}),
        ] {
            assert_eq!(Prefs::from_json(&bad).panes, PanePrefs::default(), "{bad}");
        }
    }
}
