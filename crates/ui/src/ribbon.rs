//! The ribbon (ROADMAP M11, docs/dev/interface.md, "The window's layout"): the tab row's tabs (Home, Insert,
//! Modeling,
//! Design, Analyze, View, Optimize, then the contextual Format, Visual, Table and Measure tabs a
//! selection shows), each tab's named groups as [`crate::ribbon_layout`] orders them, every
//! command as a button or a menu's item (label in the UI's language, icon, tooltip with the
//! reason when it is greyed), the registry's shortcuts, and what a click does: the File view's
//! own flows, the pane or dialog that does the job, the parameters form when the command needs
//! values ([`crate::form::open`]), else the command itself on the active document's source.
//!
//! The File tab is the Backstage (`backstage.rs`); Save, Undo and Redo are in the title row.

use egui::{RichText, Ui};
use serde_json::{Map, Value, json};

use crate::actions::{self, Call};
use crate::app::{App, Tab as View, Then};
use crate::backstage::{self, Backstage};
use crate::format_pane::Tab as FormatTab;
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::model_view::{Item, Sel};
use crate::object_menus::Extra;
use crate::panes::Pane;
use crate::registry::{self, At, Cmd, Context, Effect, Kind, Obj, Tab};
use crate::ribbon_layout::{self, Group, Item as Button, MenuButton, Own};
use crate::widgets;

/// The fixed tabs after File, in tab-row order.
pub const TABS: [Tab; 7] = [
    Tab::Home,
    Tab::Insert,
    Tab::Model,
    Tab::Design,
    Tab::Analyze,
    Tab::View,
    Tab::Optimize,
];

/// A visual selected on the canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisualSel {
    pub page: String,
    pub visual: String,
}

/// One document's command UI state (swapped with the document, as its other fields).
#[derive(Debug, Default)]
pub struct DocUi {
    /// The status bar's Stop ([`crate::stop_ui`]).
    pub stop: crate::stop_ui::StopUi,
    /// The visual selected on the canvas (the Visual tab, the visual's menu, Delete).
    pub visual: Option<VisualSel>,
    /// The other visuals selected with it, on its page (Ctrl+click, a rubber band, Ctrl+A;
    /// `crate::canvas`).
    pub more: Vec<String>,
    /// A visual to select once its page is shown (Best practices' Go to visual,
    /// `crate::analyze_ui`).
    pub reveal: Option<VisualSel>,
    /// The answer of the last read command run from a button: (id, `None` while it runs).
    pub result: Option<(&'static str, Option<Result<Value, String>>)>,
    /// That answer read for display (built on its first frame; dropped with a new run).
    pub view: Option<crate::answer::Answer>,
    /// The objects unticked in Remove unused's list ([`crate::analyze_ui::unused_ui`]).
    pub keep_unused: std::collections::BTreeSet<String>,
    /// The Edit interactions mode (`interactions.rs`): the selected visual is the source.
    pub edit_interactions: bool,
    /// The Export data dialog of a visual, while it is open.
    pub export_data: Option<crate::export_dialog::ExportData>,
    /// The Data view's state ([`crate::data_view`]).
    pub data: crate::data_view::DataView,
    /// The data point a right click on the page landed on (its `select` point), for See records.
    pub point: Option<Value>,
    /// All the points of the mark under that right click when it stands for several (a
    /// histogram bin, a Venn set), for See records.
    pub points: Option<Value>,
    /// The data column of the value that mark draws (a chart series), for See records.
    pub measure: Option<Value>,
    /// The text box editor and the Insert, Action and Page format windows (`crate::rich`).
    pub rich: crate::rich::RichUi,
    /// The visual calculations edit window, while it is open (`crate::viscalc_dialog`).
    pub viscalc: Option<crate::viscalc_dialog::Editor>,
    /// The New parameter dialog, while it is open (`crate::param_dialog`).
    pub parameter: Option<crate::param_dialog::ParamDialog>,
    /// The New date table dialog, while it is open (`crate::date_table_dialog`).
    pub date_table: Option<crate::date_table_dialog::Dialog>,
    /// The list of a workspace's reports, for a reader with none open ([`crate::backstage::reader_files`]).
    pub reader_files: Option<Box<crate::backstage::Backstage>>,
    /// Allow access to files, while it is open ([`crate::file_access`]), and the parameters of the
    /// last refresh.
    pub file_access: Option<crate::file_access::Ask>,
    /// Large results of a Databricks workspace, while the question is open ([`crate::large_results`]).
    pub large_results: Option<crate::large_results::Ask>,
    /// What this window chose for each workspace, in lower case.
    pub workspace_links: std::collections::HashMap<String, bool>,
    /// The folder allowed from the Power Query editor, and the report it was allowed for.
    pub folder_allowed: Option<(Value, String)>,
    pub refreshed: Value,
    /// The repair of the report's groups was put off ([`crate::repair_banner`]).
    pub repair_later: bool,
    /// The line the status bar said of the last refresh, and its answer ([`crate::data_load::details`]).
    pub told: Option<(String, Value)>,
    /// What a page opened shows before its data is there ([`crate::last_state`]).
    pub last_state: crate::last_state::LastState,
    /// What is kept on this computer, as Options shows it ([`crate::kept_page`]).
    pub kept: crate::kept_page::Kept,
    /// The age of the rows the project keeps ([`crate::data_age`]).
    pub data_age: crate::data_age::DataAge,
    /// How far the refresh that runs has come ([`crate::refresh_progress`]).
    pub progress: crate::refresh_progress::Progress,
    /// The Mark as date table dialog, while it is open (`crate::mark_date_dialog`).
    pub mark_date: Option<crate::mark_date_dialog::Dialog>,
    /// The Insert › Icons gallery, while it is open (`crate::icon_gallery`).
    pub icons: Option<crate::icon_gallery::Gallery>,
    /// The icons of a visual's values, while their window is open (`crate::value_icons_ui`).
    pub value_icons: Option<crate::value_icons_ui::Icons>,
    /// The Groups dialog (New group, Edit groups), while it is open (`crate::group_dialog`).
    pub group: Option<crate::group_dialog::GroupDialog>,
    /// The fields a visual shows and what to show instead, while the dialog is open
    /// (`crate::fields_dialog`).
    pub fields: Option<crate::fields_dialog::FieldsDialog>,
    /// The Quick measures dialog, while it is open (`crate::quick_dialog`).
    pub quick: Option<crate::quick_dialog::QuickDialog>,
    /// The measure it just made (table, name), for the formula bar.
    pub quick_made: Option<(String, String)>,
    /// The visual the measure asked for becomes the previous value of ([`crate::quick_dialog::compare`]).
    pub quick_compares: Option<(String, String)>,
    /// The Find and replace in DAX dialog, while it is open (`crate::bulk_dialog`).
    pub bulk_replace: Option<crate::bulk_dialog::Replace>,
    /// The New measures from a template dialog, while it is open (`crate::bulk_dialog`).
    pub bulk_template: Option<crate::bulk_dialog::Template>,
    /// The Export translations dialog, while it is open (`crate::translations_dialog`).
    pub translations_export: Option<crate::translations_dialog::Export>,
    /// The Import translations dialog, while it is open (`crate::translations_dialog`).
    pub translations_import: Option<crate::translations_dialog::Import>,
    /// The Macros window, while it is open (`crate::macros_dialog`), and whether a macro is recorded.
    pub macros: Option<crate::macros_dialog::Dialog>,
    pub recording: bool,
    /// The Value styles dialog, while it is open (`crate::value_styles_dialog`).
    pub value_styles: Option<crate::value_styles_dialog::Dialog>,
    /// The View as dialog, while it is open ([`crate::view_as`]).
    pub view_as: Option<crate::view_as::Dialog>,
    /// The owner's embed tokens dialog, while it is open ([`crate::embed_tokens`]).
    pub embed: Option<crate::embed_tokens::Dialog>,
    /// A frame's Export to PDF or Print is waiting for the server.
    pub frame_export: bool,
    /// What the last one gave, in words, and the page it was asked on ([`crate::reading::frame_said`]).
    pub frame_said: Option<(usize, String)>,
    /// The pages a frame's Export to PDF and Print take.
    pub frame_pages: crate::reading::FramePages,
    /// The Autodetect relationships dialog, while it is open ([`crate::autodetect`]).
    pub autodetect: Option<crate::autodetect::Dialog>,
    /// The Edit parameters dialog, while it is open ([`crate::param_edit`]).
    pub param_edit: Option<crate::param_edit::Dialog>,
    /// The Manage relationships list, while it is open ([`crate::relationships_dialog`]).
    pub rels: Option<crate::relationships_dialog::Manage>,
    /// The Create / Edit relationship window, while it is open.
    pub rel_edit: Option<crate::relationships_dialog::Editor>,
    /// The revision at which the dialog open now read what it writes back ([`DocUi::writes_back`]).
    pub read_at: Option<u64>,
    /// The Manage roles dialog, while it is open ([`crate::roles_dialog`]).
    pub roles: Option<crate::roles_dialog::Dialog>,
    /// The filters typed there and not saved, for when it opens again.
    pub role_drafts: Vec<crate::roles_dialog::Editor>,
    /// The Manage perspectives dialog, while it is open ([`crate::perspective_dialog`]).
    pub perspective: Option<crate::perspective_dialog::Dialog>,
    /// The Customize theme dialog, while it is open ([`crate::theme_dialog`]).
    pub theme: Option<crate::theme_dialog::Dialog>,
    /// The Visualizations pane's Theme tab: the theme it was read from and its settings.
    pub theme_tab: Option<(Value, crate::theme_dialog::Dialog)>,
    /// The custom visuals' upload, Remove window and gallery icons ([`crate::custom_visuals`]).
    pub custom_visuals: crate::custom_visuals::CvUi,
    /// The storage mode confirmation (switching to Import), while it is open ([`crate::storage_ui`]).
    pub storage: Option<crate::storage_ui::Confirm>,
    /// The Incremental refresh dialog, while it is open ([`crate::refresh_policy_dialog`]).
    pub refresh_policy: Option<crate::refresh_policy_dialog::Dialog>,
    /// The Manage aggregations dialog, while it is open ([`crate::aggs_dialog`]).
    pub aggs: Option<crate::aggs_dialog::Dialog>,
    /// The Performance analyzer pane (`crate::perf_pane`).
    pub perf: crate::perf_pane::PerfUi,
    /// What another caller just changed, lit up for a moment (`crate::flash`).
    pub flash: crate::flash::Flash,
    /// The reader's own page in a viewer that cannot click (`crate::follow`).
    pub follow: crate::follow::Follow,
    /// The Problems pane (`crate::problems_pane`).
    pub problems: crate::problems_pane::ProblemsUi,
    /// The Import notes dialog and what it lists ([`crate::import_notes`]).
    pub import_notes: crate::import_notes::ImportNotes,
    /// Get data's gallery and Navigator, while open (`crate::get_data`).
    pub get_data: Option<crate::get_data::GetData>,
    /// Data source settings, while open (`crate::source_settings`).
    pub source_settings: Option<crate::source_settings::Dialog>,
    /// File › Options and settings › Options, while open (`crate::options_dialog`).
    pub options: Option<crate::options_dialog::Dialog>,
    /// The Enter data / Edit data grid, while open (`crate::enter_data`).
    pub enter_data: Option<crate::enter_data::Grid>,
    /// The Power Query editor (Transform data), while open (`crate::pq_editor`).
    pub pq: Option<crate::pq_editor::Editor>,
    /// The DAX query view's tabs (`crate::dax_query`): pure view state, kept per document.
    pub dax_query: crate::dax_query::QueryView,
    /// The TMDL view's script tabs (`crate::tmdl_view`): pure view state, kept per document.
    pub tmdl: crate::tmdl_view::TmdlView,
}

impl DocUi {
    /// Whether a dialog is open that writes back what it read when it opened: what it sends says at which revision
    /// ([`crate::actions::READ_REVISION`]).
    pub fn writes_back(&self) -> bool {
        self.viscalc.is_some()
            || self.parameter.is_some()
            || self.date_table.is_some()
            || self.mark_date.is_some()
            || self.value_icons.is_some()
            || self.group.is_some()
            || self.fields.is_some()
            || self.quick.is_some()
            || self.bulk_replace.is_some()
            || self.bulk_template.is_some()
            || self.translations_import.is_some()
            || self.value_styles.is_some()
            || self.autodetect.is_some()
            || self.param_edit.is_some()
            || self.rels.is_some()
            || self.rel_edit.is_some()
            || self.roles.is_some()
            || self.perspective.is_some()
            || self.theme.is_some()
            || self.refresh_policy.is_some()
            || self.aggs.is_some()
            || self.enter_data.is_some()
            || self.rich.editor.is_some()
            || self.rich.action.is_some()
            || self.rich.image.is_some()
            || self.rich.page_format.is_some()
    }
}

/// The tabs the tab row shows now: the fixed ones, then the contextual ones the selection asks
/// for (a visual in the Report view; a table or column, or a measure, in the Model view).
pub fn tabs(app: &App) -> Vec<Tab> {
    let mut v = TABS.to_vec();
    v.extend(contextual(app));
    v
}

/// The contextual tabs of the selection.
pub fn contextual(app: &App) -> Vec<Tab> {
    match app.tab {
        // Desktop's order: Format, then the visual's own tab; the Edit interactions mode keeps the
        // Format tab (and its button) without a selection
        View::Report if app.cmd.visual.is_some() => vec![Tab::Format, Tab::Visual],
        View::Report if app.cmd.edit_interactions => vec![Tab::Format],
        // the Data view's Table tools, with the Column tools when a column is selected
        View::Data if app.cmd.data.table.is_some() && app.cmd.data.stat.is_none() => vec![Tab::Table],
        View::Model => match app.model_view.sel {
            Some(Sel::Table(_) | Sel::Column { .. }) => vec![Tab::Table],
            Some(Sel::Measure { .. }) => vec![Tab::Measure],
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// The view a ribbon tab shows (none: the tab keeps the current view).
pub fn view_of(tab: Tab) -> Option<View> {
    match tab {
        Tab::Insert | Tab::Design | Tab::Format | Tab::Visual => Some(View::Report),
        // the Measure tab goes with a measure of the Model view; the Modeling tab (`Tab::Model`)
        // holds commands for every view and keeps the view shown: the view rail shows the Model
        // view (`crate::view_rail`)
        Tab::Measure => Some(View::Model),
        // the Table tab is the Data view's Column tools there, the Model view's elsewhere: it
        // keeps the view
        _ => None,
    }
}

/// The ribbon tab of a view (the Validation view is Analyze's).
pub fn tab_of(view: View) -> Tab {
    match view {
        // Desktop's Data view shows Home and the Table tools: the view rail switches to it; the
        // DAX query view has its own bar
        View::Report | View::Data | View::Query => Tab::Home,
        View::Model => Tab::Model,
        View::Validation => Tab::Analyze,
        View::Tmdl => Tab::Model,
    }
}

/// Whether command `id` can run now on the active document (`Ok`), or why not in the window's
/// language. The one answer the ribbon, the menus, the palette and the form all use.
pub fn state(app: &App, id: &str) -> Result<(), String> {
    if app.runs_alone(id) {
        return Ok(());
    }
    if let Some(why) = crate::reading::frame_refusal(app, id) {
        return Err(why.to_string());
    }
    if app.shell.no_commands && !(crate::remote::through_view(id) && !app.shell.view_only) {
        return Err(app
            .lang
            .t(
                "this page follows the file: edit it in the BIcraft app or with bicraft-cli",
                "cette page suit le fichier : modifiez-le dans l'application BIcraft ou avec bicraft-cli",
            )
            .to_string());
    }
    if id == "zones.align" && app.cmd.visual.is_some() && app.cmd.more.is_empty() {
        return Err(app
            .lang
            .t("select two visuals or more", "sélectionnez au moins deux visuels")
            .to_string());
    }
    registry::enabled(
        id,
        Context {
            snap: app.loaded.as_ref().map(|l| l.snap.as_ref()),
            open: app.has_doc(),
            reader: app.reads_only(),
        },
    )
    .map_err(|why| registry::reason_text(&why, app.lang))
}

/// The ribbon card's content for `tab`: its groups in order ([`crate::ribbon_layout`]).
pub fn show(app: &mut App, ui: &mut Ui, tab: Tab) {
    let l = app.lang;
    if tab == Tab::Table && app.tab == View::Data {
        crate::data_view::column_tools(app, ui);
    }
    let groups: Vec<&Group> = ribbon_layout::groups(tab)
        .iter()
        .filter(|g| !g.items.is_empty() && g.shows(app))
        .collect();
    let width_id = |g: &Group, folded: bool| egui::Id::unique(("ribbon-group", tab, g.name, l.tag(), folded));
    let folded = folded(ui, &groups, width_id);
    for (group, folded) in groups.into_iter().zip(folded) {
        let from = ui.cursor().min.x;
        let name = registry::group_text(group.name, l);
        widgets::group(ui, l, name, |ui| {
            let Some(icon) = group.fold.filter(|_| folded) else {
                for item in group.items {
                    draw(app, ui, item);
                }
                return;
            };
            let r = widgets::menu_button(ui, icon, name, true);
            crate::key_tips::group_menu(app, ui, tab, group.name, &r).show(|ui| {
                ui.horizontal_top(|ui| {
                    for item in group.items {
                        draw(app, ui, item);
                    }
                });
            });
        });
        let (id, w) = (width_id(group, folded), ui.cursor().min.x - from);
        if ui
            .data(|d| d.get_temp::<f32>(id))
            .is_none_or(|x| (x - w).abs() > 0.5)
        {
            ui.data_mut(|d| d.insert_temp(id, w));
            ui.ctx().request_repaint();
        }
    }
}

/// Which of `groups` fold for the tab to fit its card, the last first; none until each has been
/// drawn whole once (`width_id`: where a group's width is kept, whole or folded).
fn folded(ui: &Ui, groups: &[&Group], width_id: impl Fn(&Group, bool) -> egui::Id) -> Vec<bool> {
    let mut out = vec![false; groups.len()];
    let width = |g: &Group, folded| ui.data(|d| d.get_temp::<f32>(width_id(g, folded)));
    let Some(whole) = groups
        .iter()
        .map(|g| width(g, false))
        .collect::<Option<Vec<f32>>>()
    else {
        return out;
    };
    let mut total = ui.min_rect().width() + whole.iter().sum::<f32>();
    for ((g, w), fold) in groups.iter().zip(&whole).zip(&mut out).rev() {
        if total <= ui.clip_rect().width() {
            break;
        }
        if g.fold.is_some() {
            *fold = true;
            total -= (w - width(g, true).unwrap_or(0.0)).max(0.0);
        }
    }
    out
}

fn draw(app: &mut App, ui: &mut Ui, item: &Button) {
    match item {
        Button::Big(id) => command(app, ui, id, true),
        Button::Split(id, ids) => {
            command(app, ui, id, true);
            arrow(app, ui, id, ids);
        }
        Button::Small(ids) => {
            for chunk in ids.chunks(3) {
                widgets::rows(ui, |ui| {
                    for id in chunk {
                        command(app, ui, id, false);
                    }
                });
            }
        }
        Button::Menu(m) => menu_of(app, ui, m),
        Button::Own(own, _) => self::own(app, ui, *own),
    }
}

fn command(app: &mut App, ui: &mut Ui, id: &str, big: bool) {
    if let Some(c) = registry::find(id) {
        button(app, ui, c, big);
    }
}

/// Runs the menu item picked, as its button does.
fn run_picked(app: &mut App, picked: Option<&'static str>) {
    if let Some(c) = picked.and_then(registry::find) {
        let p = prefill(app, c, None);
        invoke(app, c.id, p);
    }
}

/// The arrow of a button with a menu: each of `ids` runs as its button does, greyed with the
/// reason when it cannot run.
fn arrow(app: &mut App, ui: &mut Ui, id: &str, ids: &'static [&'static str]) {
    let l = app.lang;
    let name = registry::find(id).map_or("", |c| c.text(l));
    let label = crate::tr!(l, "{name} options", "Options : {name}", name);
    let r = widgets::split_arrow(ui, &label, widgets::RIBBON_H - 2.0);
    let picked = egui::Popup::menu(&r).show(|ui| crate::menus::items(app, ui, ids));
    run_picked(app, picked.and_then(|r| r.inner));
}

/// A button that opens a menu of commands; greyed when none of them can run.
fn menu_of(app: &mut App, ui: &mut Ui, m: &'static MenuButton) {
    let l = app.lang;
    let states: Vec<Result<(), String>> = m.ids.iter().map(|id| state(app, id)).collect();
    let on = states.iter().any(Result::is_ok);
    let r = widgets::menu_button(ui, m.icon, m.text(l), on);
    let tipped = crate::key_tips::button(app, ui, m.key, &r);
    if !on {
        let why = states.into_iter().find_map(Result::err).unwrap_or_default();
        r.on_hover_text(format!("{} {why}", l.t("Unavailable:", "Indisponible :")));
        return;
    }
    let picked = crate::key_tips::menu(app, &r, tipped).show(|ui| crate::menus::items(app, ui, m.ids));
    run_picked(app, picked.and_then(|r| r.inner));
}

/// The parts of a tab the app draws itself.
fn own(app: &mut App, ui: &mut Ui, own: Own) {
    match own {
        Own::MarkDateTable => mark_date_table(app, ui),
        Own::ViewAs => crate::view_as::ribbon(app, ui),
        Own::Check => check(app, ui),
        Own::Mobile => crate::mobile::view_group(app, ui),
        Own::PageOptions => crate::canvas::page_options(app, ui),
        Own::ShowPanes => crate::panes::toggles(app, ui),
        Own::Contrast => crate::canvas::contrast(app, ui),
        Own::Reading => crate::reading::view_group(app, ui),
        Own::ShowAsTable => crate::focus::table_button(app, ui),
        Own::Drill => crate::drill::ribbon(app, ui),
        Own::DataGroups => data_groups(app, ui),
        Own::RecordMacro => crate::macros_dialog::record_button(app, ui),
        Own::MeasureName => crate::measure_tools::name_and_table(app, ui),
        Own::MeasureFormat => crate::measure_tools::format(app, ui),
        Own::Zones => crate::zones_ui::switch(app, ui, true),
    }
}

/// The type of the visual New visual adds.
const NEW_VISUAL: &str = "columnChart";

/// Mark as date table: its dialog, on the selected table.
fn mark_date_table(app: &mut App, ui: &mut Ui) {
    let Some(c) = registry::find("table.set") else {
        return;
    };
    let l = app.lang;
    let st = state(app, c.id);
    let label = l.t("Mark as date table", "Marquer comme table de dates");
    let r = widgets::big_button(ui, Icon::Calendar, label, st.is_ok());
    let tip = match &st {
        Ok(()) => l
            .t(
                "Mark a table as the model's date table: pick its date column",
                "Marquer une table comme table de dates du modèle : choisissez sa colonne de dates",
            )
            .to_string(),
        Err(why) => why.clone(),
    };
    if r.on_hover_text(tip).clicked() && st.is_ok() {
        let p = prefill(app, c, None);
        crate::mark_date_dialog::open(app, p.get("name").and_then(Value::as_str));
    }
}

/// Analyze › Check: the Problems pane, with every problem of the model and the report.
fn check(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let on = app.tab == View::Report && crate::panes::shown(app, Pane::Problems);
    let r = widgets::toggle_button(
        ui,
        Icon::Validate,
        l.t("Check", "Vérifier"),
        app.has_doc(),
        on,
        true,
    )
    .on_hover_text(l.t(
        "Every problem of the model and the report, in the Problems pane",
        "Tous les problèmes du modèle et du rapport, dans le volet Problèmes",
    ));
    if r.clicked() {
        crate::panes::toggle(app, Pane::Problems);
    }
}

/// Data groups: the Groups dialog on the first column of the visual selected.
fn data_groups(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let st = state(app, crate::group_dialog::GROUP);
    let column = app
        .cmd
        .visual
        .as_ref()
        .and_then(|s| crate::rich::snap_visual(app, &s.page, &s.visual))
        .and_then(|v| {
            crate::panes::items_of(v)
                .into_iter()
                .find(|i| i.kind == "column")
                .and_then(|i| Some((i.table?, i.name?)))
        });
    let on = st.is_ok() && column.is_some();
    let tip = match st {
        Err(why) => why,
        Ok(()) if column.is_none() => l
            .t(
                "The visual has no column to group.",
                "Le visuel n'a pas de colonne à regrouper.",
            )
            .into(),
        Ok(()) => l
            .t(
                "Group or bin the values of the visual's first column",
                "Regrouper les valeurs de la première colonne du visuel",
            )
            .into(),
    };
    let label = l.t("Data groups", "Groupes de données");
    let r = widgets::big_button(ui, Icon::Group, label, on).on_hover_text(tip);
    if r.clicked()
        && let Some((table, column)) = column
    {
        crate::group_dialog::open(app, &table, &column);
    }
}

/// One command's button: its label and icon, greyed with the reason when it cannot run.
fn button(app: &mut App, ui: &mut Ui, c: &'static Cmd, big: bool) {
    // the Optimize tab's toggles and menu (Pause visuals, Optimization presets)
    if crate::optimize_ui::button(app, ui, c, big) {
        return;
    }
    if c.id == crate::identity_ui::COMMAND {
        crate::identity_ui::button(app, ui, c);
        return;
    }
    if c.id == crate::themes_ui::COMMAND {
        crate::themes_ui::button(app, ui, c);
        return;
    }
    let mut st = state(app, c.id);
    // Cut and Copy take the visual selected on the page shown
    if matches!(c.id, "visual.cut" | "visual.copy")
        && st.is_ok()
        && (app.tab != View::Report || app.cmd.visual.is_none())
    {
        let why = app
            .lang
            .t("select a visual first", "sélectionnez d'abord un visuel");
        st = Err(why.to_string());
    }
    let label = c.text(app.lang);
    // Edit interactions is a toggle, as in Desktop: the mode's icons run the command (the
    // palette still opens its form)
    if c.id == crate::interactions::COMMAND {
        let on = crate::interactions::on(app);
        let r = widgets::toggle_button(ui, c.icon(), label, st.is_ok() || on, on, big);
        let tipped = crate::key_tips::button(app, ui, c.id, &r);
        if r.on_hover_text(c.tooltip(
            app.lang,
            &st,
            app.caps().reserved_keys,
            ui.ctx().os(),
            app.prefs.developer,
        ))
        .clicked()
            || (tipped && (st.is_ok() || on))
        {
            crate::interactions::toggle(app);
        }
        return;
    }
    // Format painter is a toggle, as in Desktop: on with the selected visual, the next click on
    // a visual applies its formatting (crate::canvas::painter_toggle)
    if c.id == crate::canvas::PAINTER {
        let on = app.canvas.painter.is_some();
        let ready = (st.is_ok() && app.cmd.visual.is_some()) || on;
        let r = widgets::toggle_button(ui, c.icon(), label, ready, on, big);
        let tipped = crate::key_tips::button(app, ui, c.id, &r);
        let tip = if st.is_ok() && !on && app.cmd.visual.is_none() {
            app.lang
                .t(
                    "Select a visual first: its formatting is copied to the next visual you click.",
                    "Sélectionnez d'abord un visuel : sa mise en forme est copiée sur le prochain visuel cliqué.",
                )
                .to_string()
        } else {
            c.tooltip(
                app.lang,
                &st,
                app.caps().reserved_keys,
                ui.ctx().os(),
                app.prefs.developer,
            )
        };
        if r.on_hover_text(tip).clicked() || (tipped && ready) {
            crate::canvas::painter_toggle(app);
        }
        return;
    }
    let r = if big {
        widgets::big_button(ui, c.icon(), label, st.is_ok())
    } else {
        widgets::small_button(ui, c.icon(), label, st.is_ok(), false)
    };
    // its key tip (crate::key_tips): a menu button's opens its menu, the others click
    let tipped = crate::key_tips::button(app, ui, c.id, &r);
    if tipped && st.is_err() && menu_button(c.id) {
        // greyed: the command says why in the status bar, as the palette does
        let p = prefill(app, c, None);
        invoke(app, c.id, p);
        return;
    }
    // Insert › Shapes opens the menu of shapes, as Desktop's dropdown
    if c.id == "shape.add" {
        let r = r.on_hover_text(c.tooltip(
            app.lang,
            &st,
            app.caps().reserved_keys,
            ui.ctx().os(),
            app.prefs.developer,
        ));
        if st.is_ok() {
            let mut picked = None;
            crate::key_tips::menu(app, &r, tipped).show(|ui| {
                egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                    for (tile, en, fr) in crate::rich::SHAPES {
                        if ui.button(app.lang.t(en, fr)).clicked() {
                            picked = Some(*tile);
                            ui.close();
                        }
                    }
                });
            });
            if let Some(tile) = picked {
                crate::rich::insert_shape(app, tile);
            }
        }
        return;
    }
    // Align and Layer order open a menu of their `to` values (Desktop's Arrange dropdowns)
    if crate::canvas::MENU_BUTTONS.contains(&c.id) {
        let r = r.on_hover_text(c.tooltip(
            app.lang,
            &st,
            app.caps().reserved_keys,
            ui.ctx().os(),
            app.prefs.developer,
        ));
        if st.is_ok() {
            let mut picked = None;
            crate::key_tips::menu(app, &r, tipped).show(|ui| {
                for (to, en, fr) in crate::canvas::menu_items(c.id) {
                    if ui.button(app.lang.t(en, fr)).clicked() {
                        picked = Some(*to);
                        ui.close();
                    }
                }
            });
            if let Some(to) = picked {
                crate::canvas::run_menu_item(app, c, to);
            }
        }
        return;
    }
    if r.on_hover_text(c.tooltip(
        app.lang,
        &st,
        app.caps().reserved_keys,
        ui.ctx().os(),
        app.prefs.developer,
    ))
    .clicked()
        || tipped
    {
        let p = prefill(app, c, None);
        invoke(app, c.id, p);
    }
}

/// A button that opens a menu (its key tip opens it): Shapes, Align, Layer order.
fn menu_button(id: &str) -> bool {
    id == "shape.add" || crate::canvas::MENU_BUTTONS.contains(&id)
}

/// The parameters the selection gives command `c`: the page shown (or `page`, a page tab's), the
/// visual selected, the model object selected, by the kind of each parameter of its form.
pub fn prefill(app: &App, c: &Cmd, page: Option<&str>) -> Value {
    let mut out = Map::new();
    let active = app.page_names().get(app.active_page()).map(|p| p.0.clone());
    let vis = app.cmd.visual.as_ref();
    let sel = if app.tab == View::Model {
        app.model_view.sel.as_ref()
    } else {
        None
    };
    let table = match sel {
        Some(Sel::Table(t)) => Some(t.clone()),
        Some(
            Sel::Column { table, .. } | Sel::Measure { table, .. } | Sel::Item(Item::Hierarchy { table, .. }),
        ) => Some(table.clone()),
        _ => None,
    };
    // the Data view's table and column
    let (table, data_column) = if app.tab == View::Data && app.cmd.data.stat.is_none() {
        (app.cmd.data.table.clone(), app.cmd.data.column.clone())
    } else {
        (table, None)
    };
    for p in c.form {
        let v = match p.kind {
            Kind::Name(Obj::Page) => page
                .map(str::to_string)
                .or_else(|| vis.map(|v| v.page.clone()))
                .or_else(|| active.clone()),
            // (the visual whose zones the selection takes is chosen in the form)
            Kind::Name(Obj::Visual) if p.name == "as" => None,
            Kind::Name(Obj::Visual) => vis.map(|v| v.visual.clone()),
            Kind::Name(Obj::Table) => table.clone(),
            Kind::Name(Obj::CalculationGroup) => match sel {
                Some(Sel::Table(t) | Sel::Item(Item::CalcItem { group: t, .. })) => Some(t.clone()),
                _ => None,
            },
            // the Model explorer's objects
            Kind::Name(o) if matches!(sel, Some(Sel::Item(_))) => match (o, sel) {
                (Obj::CalculationItem, Some(Sel::Item(Item::CalcItem { name, .. })))
                | (Obj::Hierarchy, Some(Sel::Item(Item::Hierarchy { name, .. })))
                | (Obj::Role, Some(Sel::Item(Item::Role(name))))
                | (Obj::Culture, Some(Sel::Item(Item::Culture(name))))
                | (Obj::Expression, Some(Sel::Item(Item::Expression(name)))) => Some(name.clone()),
                _ => None,
            },
            Kind::Name(Obj::Column) => match sel {
                Some(Sel::Column { name, .. }) => Some(name.clone()),
                _ => data_column.clone(),
            },
            Kind::Name(Obj::Measure) => match sel {
                Some(Sel::Measure { name, .. }) => Some(name.clone()),
                _ => None,
            },
            Kind::Field if matches!(p.name, "from" | "to") => match sel {
                Some(Sel::Rel(i)) => rel_end(app, *i, p.name),
                _ => None,
            },
            _ => None,
        };
        if let Some(v) = v {
            out.insert(p.name.to_string(), json!(v));
        }
    }
    // the commands that take `visual` and `visuals` get the whole selection (the formatting
    // commands only when several visuals are selected: one is their `visual`)
    let sel = crate::canvas::selection(app);
    let one_format = sel.len() == 1 && crate::format_pane::MANY.contains(&c.id);
    if !sel.is_empty()
        && !one_format
        && c.form.iter().any(|p| p.name == "visuals" && p.kind == Kind::List)
        && c.form.iter().any(|p| p.kind == Kind::Name(Obj::Visual))
    {
        out.insert("visuals".into(), json!(sel));
    }
    // the title's form starts from the visual's title text (free text, edited in place)
    if c.id == "visual.set_title"
        && let Some(v) = vis
        && let Some(title) = crate::rich::snap_visual(app, &v.page, &v.visual)
            .and_then(|x| x.get("title").and_then(Value::as_str).map(str::to_string))
    {
        out.insert("title".into(), json!(title));
    }
    // a new page: the next free name at the end, as the page tabs' `+`
    if c.id == "page.add" {
        let names: Vec<String> = app.page_names().into_iter().map(|p| p.1).collect();
        let prefix = app.lang.t("Page", "Page");
        out.insert(
            "display_name".into(),
            json!(actions::new_page_name(prefix, &names)),
        );
        out.insert("index".into(), json!(names.len()));
    }
    Value::Object(out)
}

/// `Table[Column]` of one end of relationship `i` in the snapshot.
fn rel_end(app: &App, i: usize, end: &str) -> Option<String> {
    let r = app
        .loaded
        .as_ref()?
        .snap
        .pointer(&format!("/model/relationships/{i}"))?
        .clone();
    let t = r.get(format!("{end}_table"))?.as_str()?;
    let c = r.get(format!("{end}_column"))?.as_str()?;
    Some(format!("{t}[{c}]"))
}

/// Whether a click on `c` with `params` opens the parameters form: a required value is missing,
/// or the selection gave the required ones but the form has more (`column.set {table, name}`
/// would change nothing). A command with optional parameters only runs at once, but for Change
/// sources, which has nothing to do without one.
pub fn opens_form(c: &Cmd, params: &Value) -> bool {
    if c.needs_values(params) || (c.id == "sources.rebase" && no_values(params)) {
        return true;
    }
    // the visual gives the heat grid its fields; without one, the form asks for them
    if c.id == crate::heat_grid_ui::COMMAND && params.get("visual").is_some() {
        return false;
    }
    let has_required = c.form.iter().any(|p| p.required);
    let left = c.form.iter().any(|p| params.get(p.name).is_none());
    // Group names its group itself (Group 1, Group 2…), as Desktop's button; Group data names
    // its group from its values; Include and Exclude act on the points right-clicked or selected;
    // the canvas's moves give their visuals and leave `within_page` out
    has_required
        && left
        && !matches!(
            c.id,
            "page.add"
                | "visual.group"
                | "visual.group_points"
                | "visual.include"
                | "visual.exclude"
                | "visual.move"
        )
}

/// Whether `params` gives a command nothing to do: no value but `force`.
fn no_values(params: &Value) -> bool {
    params.as_object().is_none_or(|o| o.keys().all(|k| k == "force"))
}

/// The settings commands refuse to run, or change nothing, without a value: their buttons open
/// the window that has the settings. True when `id` is one of them.
fn opens_settings(app: &mut App, id: &str, params: &Value) -> bool {
    use crate::options_dialog::Page;
    use crate::theme_dialog::Section;
    if !no_values(params) {
        return false;
    }
    let section = match id {
        "model.set" => {
            crate::options_dialog::open(app, Page::SemanticModel);
            return true;
        }
        "report.settings" => {
            crate::options_dialog::open(app, Page::ReportSettings);
            return true;
        }
        "theme.set_colors" => Section::NameColors,
        "theme.set_text_classes" => Section::Text,
        "theme.set_visual_style" => Section::Visuals,
        _ => return false,
    };
    crate::theme_dialog::open(app);
    if let Some(d) = app.cmd.theme.as_mut() {
        d.section = section;
    }
    true
}

/// The commands a pane does: without a value in `params` (only the objects they act on), their
/// buttons open the pane instead of a form of parameters. True when `c` is one of them.
fn opens_pane(app: &mut App, c: &Cmd, params: &Value) -> bool {
    let objects = ["page", "visual", "visuals", "table", "name"];
    if params
        .as_object()
        .is_some_and(|o| o.keys().any(|k| !objects.contains(&k.as_str())))
    {
        return false;
    }
    let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
    let visual = params.get("visual").is_some() || params.get("visuals").is_some();
    let build = |app: &mut App, tab: FormatTab| {
        open_report_pane(app, Pane::Build);
        app.panes.format.tab = tab;
        true
    };
    // the Model view's Properties pane, on the object
    let properties = |app: &mut App, sel: Option<Sel>| {
        let Some(sel) = sel else { return false };
        crate::object_menus::run_extra(app, Extra::Properties(sel));
        true
    };
    match (c.id, c.at) {
        ("visual.set_type", _) if visual => build(app, FormatTab::Build),
        ("visual.analytics", _) if visual => build(app, FormatTab::Analytics),
        ("table.set", _) => properties(app, text("name").map(Sel::Table)),
        ("table.set_storage_mode", _) => properties(app, text("table").map(Sel::Table)),
        ("column.set", _) => {
            let sel = text("table").zip(text("name"));
            properties(app, sel.map(|(table, name)| Sel::Column { table, name }))
        }
        ("measure.set", _) => {
            let sel = text("table").zip(text("name"));
            properties(app, sel.map(|(table, name)| Sel::Measure { table, name }))
        }
        (_, At::Pane("Visualizations pane")) if visual => build(app, FormatTab::Build),
        (_, At::Pane("Format pane")) if visual => build(app, FormatTab::Format),
        (_, At::Pane("Filters pane")) => open_report_pane(app, Pane::Filters),
        (_, At::Pane("Selection pane")) => open_report_pane(app, Pane::Selection),
        ("bookmark.capture", _) => open_report_pane(app, Pane::Bookmarks),
        _ => false,
    }
}

/// Shows `pane` in the Report view.
fn open_report_pane(app: &mut App, pane: Pane) -> bool {
    if app.tab != View::Report {
        app.show_tab(View::Report);
    }
    crate::panes::open_pane(app, pane);
    true
}

/// Runs command `id` as its button does: the File view's flows for the file commands, the form
/// when values are needed, else the command on the active document (a read command's answer is
/// shown). A command that cannot run says why in the status bar.
pub fn invoke(app: &mut App, id: &str, params: Value) {
    let l = app.lang;
    let Some(c) = registry::find(id) else {
        app.error = Some(format!("✕ unknown command `{id}`"));
        return;
    };
    let export = |app: &mut App, task: backstage::Task| {
        let mut bs = Backstage::new(backstage::Page::Export);
        bs.task = task;
        app.backstage = Some(bs);
    };
    match c.id {
        "file.open" => {
            if app.caps().open_files {
                app.pick_and_open();
            } else {
                app.backstage = Some(Backstage::new(backstage::Page::Open));
            }
            return;
        }
        "model.new" if !app.has_doc() => {
            app.backstage = Some(Backstage::new(backstage::Page::Home));
            return;
        }
        "project.new" => {
            app.backstage = Some(Backstage::new(backstage::Page::Home));
            return;
        }
        // the gallery of File › New picks the template (and asks before replacing unsaved edits)
        crate::template_gallery::COMMAND => {
            match params.get("id").and_then(Value::as_str) {
                Some(id) => {
                    let name = crate::template_gallery::shown(l, None)
                        .into_iter()
                        .find(|t| t.id == id)
                        .map_or_else(|| id.to_string(), |t| t.name);
                    crate::template_gallery::pick(app, id, &name);
                }
                None => app.backstage = Some(Backstage::new(backstage::Page::Home)),
            }
            return;
        }
        "file.inspect" if app.has_doc() => {
            app.backstage = Some(Backstage::new(backstage::Page::Info));
            return;
        }
        "file.save" if app.has_doc() => {
            app.save();
            return;
        }
        "file.save_as" if app.has_doc() => return export(app, backstage::Task::SaveAs),
        backstage::DIAGNOSTICS if app.has_doc() => return backstage::copy_diagnostics(app),
        "file.convert" if app.has_doc() => return export(app, backstage::Task::Convert),
        "file.redact" if app.has_doc() => return export(app, backstage::Task::Redact),
        "model.document" if app.has_doc() => return export(app, backstage::Task::Document),
        "report.render" if app.has_doc() => return export(app, backstage::Task::Render),
        "file.diff" if app.has_doc() => return export(app, backstage::Task::Compare),
        // the canvas's clipboard (crate::canvas): the selection, the clipboards
        "visual.copy" if app.has_doc() => return crate::canvas::copy(app),
        "visual.cut" if app.has_doc() => return crate::canvas::cut(app),
        "visual.paste" if params.get("clip").is_none() && app.has_doc() => {
            return crate::canvas::paste_command(app);
        }
        "visual.duplicate" if app.has_doc() => return crate::canvas::duplicate(app),
        // Format painter without targets: the toggle (the palette's entry too)
        crate::canvas::PAINTER if params.get("to").is_none() && app.has_doc() => {
            return crate::canvas::painter_toggle(app);
        }
        "report.export_pdf" if app.has_doc() => return export(app, backstage::Task::Pdf),
        "report.print" if app.has_doc() => return export(app, backstage::Task::Print),
        // the dialog of the selected visual (Desktop's Export data), when no file is given
        "visual.export_data" if app.has_doc() && params.get("out").is_none() => {
            if let (Some(page), Some(visual)) = (
                params.get("page").and_then(Value::as_str),
                params.get("visual").and_then(Value::as_str),
            ) {
                app.cmd.visual = Some(VisualSel {
                    page: page.to_string(),
                    visual: visual.to_string(),
                });
            }
            crate::export_dialog::open(app);
            return;
        }
        _ => {}
    }
    if let Err(why) = state(app, c.id) {
        app.status = format!("{}: {why}", c.text(l));
        return;
    }
    if opens_settings(app, c.id, &params) {
        return;
    }
    // New visual: the default chart on a free place of the page, selected, as the gallery does
    if c.id == "visual.add" && params.get("visual_type").is_none() {
        if app.tab != View::Report {
            app.show_tab(View::Report);
        }
        crate::panes::add_visual(app, NEW_VISUAL);
        return;
    }
    // Remove unused lists what it would remove first
    if c.id == crate::analyze_ui::REMOVE_UNUSED && no_values(&params) {
        crate::analyze_ui::list_unused(app);
        return;
    }
    if opens_pane(app, c, &params) {
        return;
    }
    // a text box goes on the page: it is shown
    if c.id == "textbox.add" && app.tab != View::Report {
        app.show_tab(View::Report);
    }
    // Format visual opens the Build pane's Format visual tab, as Desktop's Format button does
    if crate::format_pane::intercept(app, c.id, &params) {
        return;
    }
    // the Insert tab, the text editor, the action and page format windows (`rich.rs`)
    if crate::rich::intercept(app, c.id, &params) {
        return;
    }
    // the visual calculations edit window (`viscalc_dialog.rs`): New calculation, an edit
    if crate::viscalc_dialog::intercept(app, c.id, &params) {
        return;
    }
    // New parameter's Numeric range and Fields dialogs (`param_dialog.rs`)
    if crate::param_dialog::intercept(app, c.id, &params)
        || crate::date_table_dialog::intercept(app, c.id, &params)
        || crate::icon_gallery::intercept(app, c.id, &params)
        || crate::value_icons_ui::intercept(app, c.id, &params)
        || crate::autodetect::intercept(app, c.id, &params)
        || crate::param_edit::intercept(app, c.id, &params)
        || crate::relationships_dialog::intercept(app, c.id, &params)
        || crate::roles_dialog::intercept(app, c.id, &params)
        || crate::perspective_dialog::intercept(app, c.id, &params)
        || crate::theme_dialog::intercept(app, c.id, &params)
        || crate::group_dialog::intercept(app, c.id, &params)
        || crate::fields_dialog::intercept(app, c.id, &params)
        || crate::quick_dialog::intercept(app, c.id, &params)
        || crate::bulk_dialog::intercept(app, c.id, &params)
        || crate::translations_dialog::intercept(app, c.id, &params)
        || crate::value_styles_dialog::intercept(app, c.id, &params)
        || crate::macros_dialog::intercept(app, c.id, &params)
        || crate::custom_visuals::intercept(app, c.id, &params)
        || crate::refresh_policy_dialog::intercept(app, c.id, &params)
        || crate::aggs_dialog::intercept(app, c.id, &params)
        || crate::source_settings::intercept(app, c.id, &params)
    {
        return;
    }
    // theme.set without a theme opens its form (the gallery passes `builtin`)
    if crate::identity_ui::intercept(app, c.id, &params) || crate::themes_ui::intercept(app, c.id, &params) {
        return;
    }
    // the Performance analyzer runs in its pane (`perf_pane.rs`)
    if crate::perf_pane::intercept(app, c.id, &params) {
        return;
    }
    // Get data's gallery and Navigator, the Enter data and Edit data grid
    if crate::get_data::intercept(app, c.id, &params)
        || crate::enter_data::intercept(app, c.id, &params)
        || crate::pq_editor::intercept(app, c.id, &params)
    {
        return;
    }
    // Run DAX query and Update model with changes open the DAX query view and act on its tab
    if crate::dax_query::intercept(app, c.id, &params) {
        return;
    }
    // Script TMDL fills the TMDL view; Apply without a script applies its tab
    if crate::tmdl_view::intercept(app, c.id, &params) {
        return;
    }
    // a new column is written in the formula bar, as in Desktop (its type is the expression's)
    if c.id == "column.add" && params.get("expression").is_none() {
        let table = params.get("table").and_then(Value::as_str).map(str::to_string);
        crate::formula::new_column(app, table);
        return;
    }
    // Analyze, Add the explanation as a visual and Explain the anomaly on the data point under the
    // right click: the ranked fields in the answer window, or the new visual
    if matches!(
        c.id,
        "visual.analyze" | "visual.add_analysis" | "visual.explain_anomaly"
    ) && params.get("point").is_none()
        && params.get("visual").is_some()
        && let (Some(pt), Value::Object(mut o)) = (app.cmd.point.clone(), params.clone())
    {
        o.insert("point".into(), pt);
        send(app, c, Value::Object(o));
        return;
    }
    // Group data, Include and Exclude: the point right-clicked, which the engine uses when
    // nothing is selected in the visual (the selection comes first)
    let mut params = params;
    if matches!(c.id, "visual.group_points" | "visual.include" | "visual.exclude")
        && params.get("points").is_none()
        && params.get("point").is_none()
        && let (Some(o), Some(pt)) = (params.as_object_mut(), app.cmd.point.clone())
    {
        o.insert("point".into(), pt);
    }
    // the Data view's reads draw in its grid (a table's rows, a query preview, See records)
    if matches!(c.id, "table.rows" | "query.preview" | "visual.records")
        && crate::data_view::invoke(app, c.id, &params)
    {
        return;
    }
    // a new measure is written in the formula bar, as in Desktop (the palette's Shift+Enter
    // still opens the form)
    if c.id == "measure.add" && params.get("expression").is_none() {
        let text = |k: &str| params.get(k).and_then(Value::as_str).map(str::to_string);
        crate::formula::new_measure_in(app, text("table"), text("display_folder"));
        return;
    }
    // Run tests reads the open file: a model never saved has none, its form takes a path
    let no_file = c.id == "project.test" && no_values(&params) && app.source_path().is_empty();
    if no_file || opens_form(c, &params) {
        crate::form::open(app, c.id, params);
        return;
    }
    send(app, c, params);
}

/// Sends command `c` with `params` as they are to the active document (what a click does once
/// the values are there): a new page is shown, a read command's answer goes to the answer window.
/// The control channel's `command` with every required value comes here too.
pub fn send(app: &mut App, c: &'static Cmd, params: Value) {
    let then = if c.id == "page.add" {
        Then::ShowPage
    } else if c.effect == Effect::ReadOnly || c.id == "model.refresh" {
        // a refresh shows its progress (the spinner) in the answer window, which goes when all went
        // well: the status bar then says it (`crate::data_load::refreshed`)
        app.cmd.result = Some((c.id, None));
        app.cmd.view = None;
        if c.id == "model.refresh" {
            app.cmd.refreshed = params.clone();
            crate::refresh_progress::restart(app);
        }
        Then::Show(c.id)
    } else {
        Then::Nothing
    };
    app.run(Call { id: c.id, params }, then);
}

/// The registry's shortcuts (Ctrl+Z, Ctrl+M, Delete, F5…), wherever the focus is but in a text
/// box, whose undo and keys are its own (nor
/// while a dialog, the palette or a form is open: `App::shortcuts` stops before). Ctrl+S stays
/// the app's, and Ctrl+O too where the shell has an Open dialog (the browser's Ctrl+O is `file.open`'s File view). Delete is ignored while a
/// control other than a canvas visual has the focus (a page tab deletes its page) and needs a
/// selected visual. F5 is
/// `model.refresh` on a PBIP project or a PBIX file, a reload of the file otherwise.
pub fn shortcuts(app: &mut App, ui: &Ui) {
    // a canvas visual focused from the keyboard is the selection: its keys stay the registry's
    // (Delete removes it, Ctrl+Z undoes; crate::visual_focus)
    let on_visual = crate::visual_focus::focused(app, ui.ctx()).is_some();
    if ui.ctx().text_edit_focused() {
        return;
    }
    let focused = ui.ctx().memory(|m| m.focused().is_some()) && !on_visual;
    let open_dialog = app.caps().open_files;
    let browser = app.caps().reserved_keys;
    if ui.input(|i| i.key_pressed(egui::Key::F5) && i.modifiers.is_none())
        && state(app, "model.refresh").is_err()
    {
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F5));
        app.reload();
        return;
    }
    let mut keys: Vec<(&'static Cmd, (egui::Modifiers, egui::Key))> = registry::COMMANDS
        .iter()
        .filter(|c| c.id != "file.save" && (c.id != "file.open" || !open_dialog))
        // Ctrl+C, Ctrl+X and Ctrl+V come as the shells' copy, cut and paste events (crate::canvas::keys)
        .filter(|c| !matches!(c.id, "visual.copy" | "visual.cut" | "visual.paste"))
        .filter(|c| c.id != "visual.duplicate" || (app.cmd.visual.is_some() && app.tab == View::Report))
        // Delete is the page tabs' too: it deletes a visual only when one is selected
        .filter(|c| c.id != "visual.remove" || (app.cmd.visual.is_some() && !focused))
        .filter_map(|c| c.shortcut_for(browser).and_then(chord).map(|k| (c, k)))
        .collect();
    // Ctrl+Shift+S before Ctrl+S
    keys.sort_by_key(|(_, (m, _))| std::cmp::Reverse(u8::from(m.shift) + u8::from(m.alt)));
    let hit = keys
        .into_iter()
        .find(|(_, (m, k))| ui.input_mut(|i| i.consume_key(*m, *k)));
    if let Some((c, _)) = hit {
        let p = prefill(app, c, None);
        invoke(app, c.id, p);
    }
}

/// A chord as egui reads it: `Ctrl+Shift+S`, `F5`, `Delete`.
pub fn chord(s: &str) -> Option<(egui::Modifiers, egui::Key)> {
    let mut m = egui::Modifiers::NONE;
    let mut key = None;
    for part in s.split('+') {
        match part {
            "Ctrl" => m |= egui::Modifiers::COMMAND,
            "Shift" => m |= egui::Modifiers::SHIFT,
            "Alt" => m |= egui::Modifiers::ALT,
            k => key = egui::Key::from_name(k),
        }
    }
    key.map(|k| (m, k))
}

/// The answer of a read command run from a button, in a window (DeckCraft's dialog frame): its
/// grid or key/value tree with the JSON toggle (`answer.rs`), Close; an error on `err_soft`.
pub fn result_ui(app: &mut App, ctx: &egui::Context) {
    let l = app.lang;
    let Some((id, answer)) = app.cmd.result.take() else {
        return;
    };
    let t = crate::theme::Tokens::of(app.prefs.theme);
    let title = registry::find(id).map_or(id, |c| c.text(l));
    let lines = match &answer {
        Some(Ok(v)) => crate::readable::of(app, id, v),
        _ => None,
    };
    let progress = match (&answer, id) {
        (None, "model.refresh") => crate::refresh_progress::shown(app, ctx.input(|i| i.time)),
        _ => None,
    };
    let policy_left: Vec<String> = answer
        .as_ref()
        .and_then(|r| r.as_ref().ok()?.get("policy_not_applied")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(str::to_string))
        .collect();
    let mut policy = false;
    let developer = app.prefs.developer;
    let mut picked = None;
    let mut open = true;
    let mut close = false;
    let mut act = None;
    let view = &mut app.cmd.view;
    let keep = &mut app.cmd.keep_unused;
    let mut ticked = None;
    // the window's margins and the 40 points it is raised by
    let room = ctx.content_rect().size() - egui::vec2(48.0, 96.0);
    egui::Window::new(title)
        .id(egui::Id::unique("bicraft-command-result"))
        .collapsible(false)
        .resizable(true)
        .default_size([640.0_f32.min(room.x), 440.0_f32.min(room.y)])
        .anchor(egui::Align2::CENTER_CENTER, [0.0, -40.0])
        .open(&mut open)
        .show(ctx, |ui| {
            if developer {
                ui.label(RichText::new(id).monospace().color(t.text_dim));
            }
            // the answer scrolls above the footer
            let h = (ui.available_height().min(room.y - 40.0) - 48.0).max(100.0);
            egui::ScrollArea::vertical()
                .id_salt("bicraft-command-answer-body")
                .max_height(h)
                .min_scrolled_height(h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    widgets::page_keys(ui);
                    match &answer {
                        None => match &progress {
                            Some(p) => crate::refresh_progress::show(ui, p, l, &t),
                            None => {
                                ui.spinner();
                            }
                        },
                        Some(Ok(v)) => {
                            // a refresh: one line, then its per-table results as a grid
                            let v = if id == "model.refresh" {
                                ui.label(RichText::new(refresh_summary(v, l)).color(t.ok));
                                refresh_warnings(ui, v, &policy_left, l);
                                v.get("tables").unwrap_or(v)
                            } else {
                                v
                            };
                            // Best practices: the report findings first, with Go to and Fix
                            if id == "model.analyze" {
                                act = crate::analyze_ui::show(ui, v, l, &t);
                            }
                            // Remove unused: the objects with boxes; Remove is in the footer
                            if id == crate::analyze_ui::REMOVE_UNUSED {
                                ticked = crate::analyze_ui::unused_ui(ui, v, keep, l, &t);
                                return;
                            }
                            // Show lineage: the tree, indented (`lineage_ui.rs`)
                            if id == crate::lineage_ui::LINEAGE {
                                crate::lineage_ui::show(ui, v, l, &t);
                                return;
                            }
                            // in words, the answer as it came behind Details
                            if let Some(lines) = &lines {
                                picked = crate::readable::show(ui, lines, l, &t);
                                ui.add_space(6.0);
                                egui::CollapsingHeader::new(l.t("Details", "Détails"))
                                    .id_salt("bicraft-command-details")
                                    .show(ui, |ui| {
                                        let a = view.get_or_insert_with(|| crate::answer::Answer::new(v));
                                        let id = egui::Id::unique("cmd-answer");
                                        crate::answer::show(ui, v, a, id, 320.0, l);
                                    });
                                return;
                            }
                            let a = view.get_or_insert_with(|| crate::answer::Answer::new(v));
                            if a.is_empty() {
                                ui.label(RichText::new(format!("✓ {}", l.t("Done", "Terminé"))).color(t.ok));
                            } else {
                                let h = (ui.available_height() - 40.0).max(160.0);
                                crate::answer::show(ui, v, a, egui::Id::unique("cmd-answer"), h, l);
                            }
                        }
                        Some(Err(e)) => {
                            egui::Frame::new()
                                .fill(t.err_soft)
                                .corner_radius(egui::CornerRadius::same(8))
                                .inner_margin(egui::Margin::symmetric(10, 6))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "✕ {}",
                                            crate::app::clip(&crate::engine_words::said(l, e), 4000)
                                        ))
                                        .color(t.err_text),
                                    );
                                });
                            if ui.button(l.t("Copy", "Copier")).clicked() {
                                ui.ctx().copy_text(e.clone());
                            }
                        }
                    }
                });
            let remove = ticked
                .as_ref()
                .map(|o| crate::tr!(l, "Remove ({n})", "Supprimer ({n})", n = o.len()));
            let primary = remove.as_deref().map(|label| crate::widgets::Primary {
                label,
                enabled: ticked.as_ref().is_some_and(|o| !o.is_empty()),
                why: l.t("Tick an object first", "Cochez d'abord un objet"),
            });
            // a refresh that left an incremental refresh policy aside offers to apply it
            let apply = !policy_left.is_empty();
            let primary = primary.or_else(|| {
                apply.then(|| crate::widgets::Primary {
                    label: l.t(
                        "Apply the refresh policy",
                        "Appliquer la stratégie d'actualisation",
                    ),
                    enabled: true,
                    why: "",
                })
            });
            let cancel = match primary {
                Some(_) => l.t("Cancel", "Annuler"),
                None => l.t("Close", "Fermer"),
            };
            let footer = crate::widgets::dialog_footer(ui, primary, cancel, |_| {});
            if footer.ok() {
                policy = apply;
                act = ticked.take().map(crate::analyze_ui::Act::Remove);
            }
            close |= footer.cancel.clicked();
        });
    if policy && let Some(c) = registry::find(id) {
        let mut params = app.cmd.refreshed.clone();
        if !params.is_object() {
            params = json!({});
        }
        params["tables"] = json!(policy_left);
        params["apply_refresh_policy"] = json!(true);
        send(app, c, params);
        return;
    }
    if !open || close || picked.is_some() || crate::keyboard::escape(ctx) {
        app.cmd.view = None;
    } else {
        app.cmd.result = Some((id, answer));
    }
    if let Some(act) = act {
        crate::analyze_ui::apply(app, act);
    }
    if let Some(go) = picked {
        crate::readable::apply(app, go);
    }
}

/// What a refresh warns of, under its line. `left`: the tables whose refresh policy was not applied, which the
/// window's button applies.
fn refresh_warnings(ui: &mut Ui, v: &Value, left: &[String], l: Lang) {
    /// Most of them shown; the answer has them all.
    const MOST: usize = 20;
    for table in left.iter().take(MOST) {
        ui.label(crate::tr!(
            l,
            "⚠ {table}: its incremental refresh policy was not applied. The rows are those from RangeStart to RangeEnd.",
            "⚠ {table} : sa stratégie d'actualisation incrémentielle n'a pas été appliquée. Les lignes sont celles de RangeStart à RangeEnd.",
            table
        ));
    }
    let said = v.get("warnings").and_then(Value::as_array).into_iter().flatten();
    // (those of the policies are the lines above)
    let others = said
        .filter_map(Value::as_str)
        .filter(|w| left.is_empty() || !w.contains("apply_refresh_policy: true"));
    for w in others.take(MOST) {
        let w = crate::engine_words::said(l, w);
        ui.label(format!("⚠ {}", crate::app::clip(&w, 1000)));
    }
}

/// Every command id the ribbon's tabs show a button or a menu item for (the coverage test reads
/// it).
pub fn ribbon_ids() -> Vec<&'static str> {
    TABS.iter()
        .chain([Tab::Format, Tab::Visual, Tab::Table, Tab::Measure].iter())
        .flat_map(|t| ribbon_layout::commands(*t))
        .collect()
}

/// The line above a refresh's per-table grid: tables refreshed, kept, time, where.
pub fn refresh_summary(v: &Value, l: Lang) -> String {
    let n = v.get("tables").and_then(Value::as_array).map_or(0, Vec::len);
    let kept = v.get("kept").and_then(Value::as_u64).unwrap_or(0);
    let ms = v.get("elapsed_ms").and_then(Value::as_u64).unwrap_or(0);
    let secs = l.decimals(format!("{:.1}", ms as f64 / 1000.0));
    let skipped = v.get("skipped").and_then(Value::as_array).map_or(0, Vec::len);
    let mut s = crate::tr!(
        l,
        "✓ {n} tables refreshed, {kept} kept, in {secs} s",
        "✓ {n} tables actualisées, {kept} conservées, en {secs} s",
        n,
        kept,
        secs
    );
    if skipped > 0 {
        s.push_str(&crate::tr!(
            l,
            " ({skipped} skipped)",
            " ({skipped} ignorées)",
            skipped
        ));
    }
    // the tables whose sources did not change since the last refresh (model.refresh's `reused`)
    let reused = v.get("reused").and_then(Value::as_array).map_or(0, Vec::len);
    if reused > 0 {
        s.push_str(&crate::tr!(
            l,
            " ({reused} reused, sources unchanged)",
            " ({reused} réutilisées, sources inchangées)",
            reused
        ));
    }
    s
}
