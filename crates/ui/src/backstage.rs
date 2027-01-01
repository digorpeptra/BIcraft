//! The File view (Backstage): a full-window view that replaces the ribbon, the page and the status
//! bar until Escape or the back arrow returns to the document; with nothing open it is the start
//! screen. A side menu picks a page (Home, Open, Info, Export); Save and Close act at once. Every
//! action runs an engine command through [`App::run`] ([`crate::actions`]); the state here is UI
//! state only and never saved. Recent files are listed by path, split as text: nothing on disk is
//! read until one is picked.
//!
//! Ported from DeckCraft `crates/ui-egui/src/backstage.rs` and `backstage/files.rs` @ c252a68
//! (MIT OR Apache-2.0, © 2026 ArtCraft Team and the DeckCraft contributors): the side menu
//! (`NAV_W`, `nav_item`, `separator`, the keyboard walk), `split_path`, the recent-file rows with
//! their "Remove from Recent" button, `place_row`, `square_button`, `task`, `heading`, `dim`,
//! `arrow_link`, `search`. Adapted to BIcraft: its pages (Home, Open with Recent / Browse /
//! Servers, Info, Export with Save, Save As, Convert, Render, Compare), the format badges, the
//! dates and pins, the workspace files of the browser, the never-crash rules (no indexing, capped
//! lists), the strings in English and French.

use std::path::PathBuf;

use egui::{Align2, CornerRadius, Key, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::Value;

use crate::App;
use crate::actions::{self, CONVERT_FORMATS};
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::language;
use crate::prefs::Recent;
use crate::theme::{self, Tokens};
use crate::widgets::{self, Why};

/// Narrowest the side menu gets; it widens to its longest label ([`nav_width`]).
pub const NAV_W: f32 = 160.0;
/// Where a side-menu label starts, and the room kept after it.
const LABEL_X: f32 = 44.0;
const LABEL_PAD: f32 = 18.0;
const ITEM_H: f32 = 40.0;
const BACK_H: f32 = 46.0;
/// A page narrower than this may not hold its columns.
const PAGE_NARROW: f32 = 760.0;
/// The widest a page's content grows.
const CONTENT_W: f32 = 1100.0;
/// Most rows a list draws (the search narrows the rest).
pub const MAX_LIST_ROWS: usize = 500;
/// Recent files on Home (the rest are on Open).
const HOME_RECENT: usize = 8;

/// The File tab's commands Info lists as task rows (the others have their own page or task).
pub const INFO_COMMANDS: [&str; 4] = ["model.new", "objects.import", "about.licenses", DIAGNOSTICS];

/// About's Copy diagnostics: the engine's lines, then the app's own, to the clipboard.
pub const DIAGNOSTICS: &str = "about.diagnostics";

/// The commands listed under the Export page's tasks.
pub const EXPORT_COMMANDS: [&str; 4] = [
    "report.extract",
    "report.check",
    "query.export_template",
    "source.export_pbids",
];

/// Every engine command the File view runs (the registry's File tab; the coverage test reads it):
/// Open and Recent, Save, Save As, New, Info, the Export tasks, [`EXPORT_COMMANDS`], [`INFO_COMMANDS`]
/// and the two windows of Options.
pub const IDS: &[&str] = &[
    "file.open",
    "file.save",
    "file.save_as",
    "project.new",
    "file.inspect",
    "file.convert",
    "file.redact",
    "model.document",
    "report.render",
    "report.export_pdf",
    "report.print",
    "report.settings",
    "model.set",
    "report.check",
    "report.extract",
    "query.export_template",
    "source.export_pbids",
    "file.diff",
    "model.new",
    "template.new",
    "objects.import",
    "about.licenses",
    DIAGNOSTICS,
];

/// A page of the File view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Home,
    Open,
    Info,
    Export,
    /// Options and settings: the current file's Report settings (`crate::options_page`).
    Options,
}

impl Page {
    pub fn label(self, l: Lang) -> &'static str {
        match self {
            Page::Home => l.t("Home", "Accueil"),
            Page::Open => l.t("Open", "Ouvrir"),
            Page::Info => l.t("Info", "Informations"),
            Page::Export => l.t("Export", "Exporter"),
            Page::Options => l.t("Options and settings", "Options et paramètres"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Page::Home => Icon::Home,
            Page::Open => Icon::Folder,
            Page::Info => Icon::Info,
            Page::Export => Icon::Export,
            Page::Options => Icon::Settings,
        }
    }

    /// Pages about the open document (hidden on the start screen).
    pub fn needs_doc(self) -> bool {
        matches!(self, Page::Info | Page::Export)
    }
}

/// A side-menu entry: a page, or an action that runs at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nav {
    Page(Page),
    Save,
    SaveAs,
    Close,
    /// Closes the window (where the shell can: [`crate::shell::Caps::quit`]).
    Quit,
}

impl Nav {
    pub(crate) fn label(self, l: Lang) -> &'static str {
        match self {
            Nav::Page(p) => p.label(l),
            Nav::Save => l.t("Save", "Enregistrer"),
            Nav::SaveAs => l.t("Save As", "Enregistrer sous"),
            Nav::Close => l.t("Close", "Fermer"),
            Nav::Quit => l.t("Quit", "Quitter"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Nav::Page(p) => p.icon(),
            Nav::Save => Icon::Save,
            Nav::SaveAs => Icon::Save,
            Nav::Close | Nav::Quit => Icon::Close,
        }
    }
}

/// The side menu in keyboard order; with nothing open only Home, Open and Options, then Quit where
/// the window can close itself.
pub fn entries(has_doc: bool, quit: bool) -> Vec<Nav> {
    let mut v = vec![Nav::Page(Page::Home), Nav::Page(Page::Open)];
    if has_doc {
        v.extend([
            Nav::Page(Page::Info),
            Nav::Save,
            Nav::SaveAs,
            Nav::Page(Page::Export),
            Nav::Page(Page::Options),
            Nav::Close,
        ]);
    } else {
        v.push(Nav::Page(Page::Options));
    }
    if quit {
        v.push(Nav::Quit);
    }
    v
}

/// Open: the place listed on the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Recent,
    /// The browser: the files of the server workspace.
    Browse,
    /// The desktop: the remembered servers.
    Servers,
}

/// Export: the task shown on the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Task {
    SaveAs,
    Convert,
    Pdf,
    Print,
    Render,
    Data,
    Compare,
    Redact,
    Document,
}

impl Task {
    pub const ALL: [Task; 9] = [
        Task::SaveAs,
        Task::Convert,
        Task::Pdf,
        Task::Print,
        Task::Render,
        Task::Data,
        Task::Compare,
        Task::Redact,
        Task::Document,
    ];

    /// The id of its output ([`Then::Output`]).
    pub fn id(self) -> &'static str {
        match self {
            Task::SaveAs => "save_as",
            Task::Convert => "convert",
            Task::Pdf => "pdf",
            Task::Print => "print",
            Task::Render => "render",
            Task::Data => "data_setting",
            Task::Compare => "compare",
            Task::Redact => "redact",
            Task::Document => "document",
        }
    }

    pub(crate) fn label(self, l: Lang) -> &'static str {
        match self {
            Task::SaveAs => l.t("Save As", "Enregistrer sous"),
            Task::Convert => l.t("Convert to another format", "Convertir dans un autre format"),
            Task::Pdf => l.t("Export to PDF", "Exporter en PDF"),
            Task::Print => l.t("Print", "Imprimer"),
            Task::Render => l.t("Render the page to PNG", "Rendre la page en PNG"),
            Task::Data => l.t("Export data setting", "Paramètre d'export des données"),
            Task::Compare => l.t("Compare with another file", "Comparer avec un autre fichier"),
            Task::Redact => l.t("Redact a copy for sharing", "Copie anonymisée à partager"),
            Task::Document => l.t("Document the model", "Documenter le modèle"),
        }
    }

    fn icon(self) -> Icon {
        match self {
            Task::SaveAs => Icon::Save,
            Task::Convert => Icon::Export,
            Task::Pdf => Icon::Export,
            Task::Print => Icon::Print,
            Task::Render => Icon::Chart,
            Task::Data => Icon::Settings,
            Task::Compare => Icon::Copy,
            Task::Redact => Icon::Lock,
            Task::Document => Icon::List,
        }
    }
}

/// The File view's state while it is open.
#[derive(Clone, Debug)]
pub struct Backstage {
    pub page: Page,
    pub place: Place,
    pub task: Task,
    /// Search text of Home and Open.
    pub query: String,
    /// Convert: the target format (an id of [`CONVERT_FORMATS`]).
    pub format: &'static str,
    /// The name typed for the task's target when the shell has no Save dialog (the browser: a
    /// workspace-relative name).
    pub target: String,
    /// New project: the name being typed (the dialog is open).
    pub new_name: Option<String>,
    /// Its box takes the focus at the next frame.
    pub new_name_focus: bool,
    /// New from a template: the template picked.
    pub template: Option<PathBuf>,
    /// New › Report templates: the category shown (`None`: all; [`crate::template_gallery`]).
    pub template_category: Option<&'static str>,
    /// Export to PDF: which pages (`all`, `current` or `range`), the range typed, hidden pages.
    pub pdf_pages: &'static str,
    pub pdf_range: String,
    pub pdf_hidden: bool,
    /// Export to PDF: an archival file (PDF/A-2b).
    pub pdf_archive: bool,
    /// Export to PDF: the high-contrast palette; `None` follows View › High-contrast colours.
    pub pdf_contrast: Option<bool>,
    /// Print: the high-contrast palette.
    pub print_contrast: bool,
    /// Redact a copy: what it replaces on request (`file.redact {data, texts, pictures}`).
    pub redact: actions::Redact,
    /// Document the model: the format (an id of [`DOC_FORMATS`]), where each object is used,
    /// hidden objects, and the Power Query text (`full`, `redact` or `omit`; `model.document`).
    pub doc_format: &'static str,
    pub doc_usage: bool,
    pub doc_hidden: bool,
    pub doc_m: &'static str,
    /// The other reports whose usage the document lists (`model.document {reports}`).
    pub doc_reports: Vec<String>,
}

impl Backstage {
    pub fn new(page: Page) -> Backstage {
        Backstage {
            page,
            place: Place::Recent,
            task: Task::SaveAs,
            query: String::new(),
            format: "pbix",
            target: String::new(),
            new_name: None,
            new_name_focus: false,
            template: None,
            template_category: None,
            pdf_pages: "all",
            pdf_range: String::new(),
            pdf_hidden: false,
            pdf_archive: false,
            pdf_contrast: None,
            print_contrast: false,
            redact: actions::Redact::default(),
            doc_format: "html",
            doc_usage: true,
            doc_hidden: true,
            doc_m: "full",
            doc_reports: Vec::new(),
        }
    }

    /// Open, on the files of the server workspace ([`App::list_files`] asks for them).
    pub fn browse() -> Backstage {
        Backstage {
            place: Place::Browse,
            ..Backstage::new(Page::Open)
        }
    }

    /// Shows `page`, as a click in the side menu does.
    pub fn go(&mut self, page: Page) {
        if self.page != page {
            self.query.clear();
        }
        self.page = page;
    }
}

/// What a click asked for, applied after drawing.
#[derive(Default)]
struct Outcome {
    close: bool,
    page: Option<Page>,
}

/// Runs a side-menu action. Returns the page to show, or `None` to close the view.
fn act(app: &mut App, ctx: &egui::Context, bs: &mut Backstage, nav: Nav) -> Option<Page> {
    match nav {
        Nav::Page(p) => Some(p),
        Nav::Save => {
            app.save();
            None
        }
        Nav::SaveAs => {
            bs.task = Task::SaveAs;
            Some(Page::Export)
        }
        Nav::Close => {
            app.ask_close(app.active_doc());
            Some(bs.page)
        }
        Nav::Quit => {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            Some(bs.page)
        }
    }
}

/// The widget of the side menu's entry `i`.
fn entry_id(i: usize) -> egui::Id {
    egui::Id::unique("bicraft-backstage-entry").with(i)
}

/// The side menu's entry the keyboard enters the File view on: the page shown.
pub fn nav_id(app: &App, bs: &Backstage) -> Option<egui::Id> {
    entries(app.has_doc(), app.caps().quit)
        .iter()
        .position(|x| *x == Nav::Page(bs.page))
        .map(entry_id)
}

/// The File view's own keys: Escape goes back to the document; Up and Down walk the side menu (a
/// page shows as soon as it has the focus). True when the key was used.
pub fn key(app: &mut App, ctx: &egui::Context, key: Key) -> bool {
    let has_doc = app.has_doc();
    let all = entries(has_doc, app.caps().quit);
    if key == Key::Escape {
        if has_doc {
            app.backstage = None;
        }
        return has_doc;
    }
    let focused = ctx.memory(|m| m.focused());
    let on = (0..all.len()).find(|i| focused == Some(entry_id(*i)));
    let Some(bs) = app.backstage.as_mut() else {
        return false;
    };
    // the arrows move the focus of any other control as they do everywhere
    if !matches!(key, Key::ArrowDown | Key::ArrowUp) || (on.is_none() && focused.is_some()) {
        return false;
    }
    let n = all.len().max(1);
    let cur = on.or_else(|| all.iter().position(|x| *x == Nav::Page(bs.page)));
    let next = match (cur, key == Key::ArrowDown) {
        (None, _) => 0,
        (Some(i), true) => (i + 1) % n,
        (Some(i), false) => (i + n - 1) % n,
    };
    ctx.memory_mut(|m| {
        m.request_focus(entry_id(next));
        m.move_focus(egui::FocusDirection::None);
    });
    if let Some(Nav::Page(p)) = all.get(next) {
        bs.go(*p);
    }
    true
}

/// Draws the File view in place of the ribbon, the document and the status bar.
pub fn show(app: &mut App, ui: &mut Ui) {
    let Some(mut bs) = app.backstage.take() else {
        return;
    };
    app.close_backstage_now = false;
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let has_doc = app.has_doc();
    if !has_doc && bs.page.needs_doc() {
        bs.page = Page::Home;
    }
    // no status bar here to say the window's messages
    crate::reading::said(app, ui);
    let mut out = Outcome::default();
    let all = entries(has_doc, app.caps().quit);
    let nav_w = nav_width(ui.ctx(), &all, l);
    let menu = egui::Panel::left("bicraft-backstage-nav")
        .exact_size(nav_w)
        .resizable(false)
        .frame(egui::Frame::NONE.fill(t.chrome))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if has_doc {
                let (r, resp) = ui.allocate_exact_size(vec2(nav_w, BACK_H), Sense::click());
                let label = l.t("Back", "Retour");
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
                let c = pos2(r.left() + 26.0, r.center().y);
                if resp.hovered() {
                    ui.painter().circle_filled(c, 17.0, t.hover);
                }
                icons::paint(
                    ui.painter(),
                    Rect::from_center_size(c, vec2(22.0, 22.0)),
                    Icon::Back,
                    t.text,
                    false,
                );
                if resp.on_hover_text(l.t("Back (Esc)", "Retour (Échap)")).clicked() {
                    out.close = true;
                }
            } else {
                ui.add_space(BACK_H);
            }
            for (i, nav) in all.iter().enumerate() {
                if i == 2 {
                    separator(ui, &t, nav_w);
                }
                if nav_item(ui, *nav, &bs, i, &t, l, nav_w).clicked() {
                    match act(app, ui.ctx(), &mut bs, *nav) {
                        None => out.close = true,
                        Some(p) => out.page = Some(p),
                    }
                }
            }
        });
    let page = egui::CentralPanel::default()
        .frame(egui::Frame::NONE.fill(t.card))
        .show(ui, |ui| {
            // in a narrow window what cannot wrap scrolls sideways
            // (beside its own bar down, which would alone make it wider than its place)
            let page_w = ui.available_width() - ui.spacing().scroll.allocated_width();
            let narrow = page_w < PAGE_NARROW;
            egui::ScrollArea::new([narrow, true])
                .id_salt("bicraft-backstage-page")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin {
                            left: 48,
                            right: 36,
                            top: 22,
                            bottom: 32,
                        })
                        .show(ui, |ui| {
                            ui.set_max_width((page_w - 84.0).min(CONTENT_W));
                            if bs.page != Page::Home {
                                ui.label(
                                    RichText::new(bs.page.label(l))
                                        .font(theme::bold(22.0))
                                        .color(t.text),
                                );
                                ui.add_space(16.0);
                            }
                            if let Some(e) = app.error.clone() {
                                if widgets::error_bar(ui, "file", &e, l.t("Close", "Fermer")) {
                                    app.error = None;
                                }
                                ui.add_space(8.0);
                            }
                            match bs.page {
                                Page::Home => home(app, ui, &mut bs, &mut out),
                                Page::Open => open_page(app, ui, &mut bs),
                                Page::Info => info(app, ui),
                                Page::Export => export(app, ui, &mut bs),
                                Page::Options => crate::options_page::show(app, ui),
                            }
                        });
                });
        });
    use crate::keyboard::{Section, section};
    section(app, ui, Section::File, menu.response.rect);
    section(app, ui, Section::Main, page.response.rect);
    new_dialog(app, ui.ctx(), &mut bs);
    if let Some(page) = out.page {
        bs.go(page);
    }
    // a command run from a page may have closed the view itself (a new document); keep that
    if out.close && app.has_doc() {
        app.backstage = None;
    } else if app.backstage.is_none() && !app.close_backstage_now {
        app.backstage = Some(bs);
    }
    app.close_backstage_now = false;
}

// ---------------------------------------------------------------- side menu

/// The side menu's width: [`NAV_W`], or wider when a label (bold, as when selected) would not fit,
/// as French's "Options et paramètres" does.
pub(crate) fn nav_width(ctx: &egui::Context, all: &[Nav], l: Lang) -> f32 {
    let widest = ctx.fonts_mut(|f| {
        all.iter()
            .map(|n| {
                f.layout_no_wrap(n.label(l).to_string(), theme::bold(13.0), egui::Color32::WHITE)
                    .size()
                    .x
            })
            .fold(0.0_f32, f32::max)
    });
    NAV_W.max((LABEL_X + widest + LABEL_PAD).ceil())
}

fn nav_item(
    ui: &mut Ui,
    nav: Nav,
    bs: &Backstage,
    index: usize,
    t: &Tokens,
    l: Lang,
    width: f32,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(vec2(width, ITEM_H));
    let resp = ui.interact(rect, entry_id(index), Sense::click());
    let selected = nav == Nav::Page(bs.page);
    let label = nav.label(l);
    if matches!(nav, Nav::Page(_)) {
        widgets::is_tab(&resp, selected, label);
    } else {
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    }
    let p = ui.painter();
    let row = rect.shrink2(vec2(6.0, 1.0));
    if resp.hovered() {
        p.rect_filled(row, CornerRadius::same(4), t.hover);
    }
    if selected {
        p.rect_stroke(
            row,
            CornerRadius::same(4),
            Stroke::new(1.0, t.border),
            StrokeKind::Inside,
        );
    }
    if selected {
        p.rect_filled(
            Rect::from_min_size(pos2(row.left(), row.top() + 8.0), vec2(3.0, row.height() - 16.0)),
            CornerRadius::same(1),
            t.accent,
        );
    }
    let ink = if selected { t.contextual } else { t.text };
    icons::paint(
        p,
        Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), vec2(16.0, 16.0)),
        nav.icon(),
        t.text,
        false,
    );
    p.text(
        pos2(rect.left() + 44.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        if selected {
            theme::bold(13.0)
        } else {
            theme::font(13.0)
        },
        ink,
    );
    resp
}

fn separator(ui: &mut Ui, t: &Tokens, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 13.0), Sense::hover());
    let y = rect.center().y;
    ui.painter().line_segment(
        [pos2(rect.left() + 20.0, y), pos2(rect.right() - 14.0, y)],
        Stroke::new(1.0, t.separator),
    );
}

// ---------------------------------------------------------------- shared pieces

fn heading(ui: &mut Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    ui.label(RichText::new(text).font(theme::bold(16.0)).color(t.text));
    ui.add_space(8.0);
}

fn dim(ui: &mut Ui, text: &str) {
    let t = Tokens::get(ui.ctx());
    ui.label(RichText::new(text).font(theme::font(12.5)).color(t.text_dim));
}

/// A link with an arrow (More files →): true when clicked.
fn arrow_link(ui: &mut Ui, text: &str) -> bool {
    let t = Tokens::get(ui.ctx());
    ui.add(
        egui::Label::new(
            RichText::new(format!("{text}  →"))
                .font(theme::font(12.5))
                .color(t.contextual),
        )
        .sense(Sense::click()),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
    .clicked()
}

/// A search box.
fn search(ui: &mut Ui, query: &mut String, hint: &str, width: f32) {
    ui.add(
        crate::text_box::TextEdit::singleline(query)
            .hint_text(hint)
            .char_limit(200)
            .desired_width(width.min(ui.available_width())),
    )
    .accessible_name(hint);
}

/// File name and folder of a path, split as text (nothing on disk is read).
pub fn split_path(path: &str) -> (String, String) {
    let cut = path.rfind(['/', '\\']);
    match cut {
        Some(i) => {
            let name = path.get(i + 1..).unwrap_or("");
            let folder = path.get(..i).unwrap_or("");
            if name.is_empty() {
                (path.to_string(), String::new())
            } else {
                (name.to_string(), folder.to_string())
            }
        }
        None => (path.to_string(), String::new()),
    }
}

/// The format of a file name, from its extension: `PBIX`, `PBIP`, `PBIT`, `BIM` (`""` otherwise).
pub fn format_of(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pbix" => "PBIX",
        "pbip" => "PBIP",
        "pbit" => "PBIT",
        "bim" => "BIM",
        "xlsx" => "XLSX",
        "xlsm" => "XLSM",
        "png" => "PNG",
        _ => "",
    }
}

/// `2026-11-04` for seconds since 1970 (UTC; `—` when unknown).
pub fn fmt_date(secs: u64) -> String {
    if secs == 0 {
        return "—".to_string();
    }
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let (y, m, d) = bicraft_locale::calendar::civil_from_days(days);
    format!("{y:04}-{m:02}-{d:02}")
}

/// `12.3 MB` for a byte count, `12,3 Mo` in French.
pub fn fmt_bytes(n: u64, l: Lang) -> String {
    if n < 1024 {
        return crate::trn!(l, n, ["{n} byte", "{n} bytes"], ["{n} octet", "{n} octets"]);
    }
    let units = [
        l.t("{size} KB", "{size} Ko"),
        l.t("{size} MB", "{size} Mo"),
        l.t("{size} GB", "{size} Go"),
        l.t("{size} TB", "{size} To"),
    ];
    let mut v = n as f64 / 1024.0;
    let mut u = 0usize;
    while v >= 1024.0 && u + 1 < units.len() {
        v /= 1024.0;
        u += 1;
    }
    let size = l.decimals(format!("{v:.1}"));
    crate::i18n::fill(units.get(u).copied().unwrap_or("{size}"), &[("size", &size)])
}

/// How full the server's workspace is, for those who edit it (`view.storage`), and whether it is nearly full; `None` where no
/// quota is set.
pub(crate) fn storage(snap: &Value, l: Lang) -> Option<(String, bool)> {
    let s = snap.pointer("/view/storage")?;
    let (used, quota) = (s.get("used")?.as_u64()?, s.get("quota")?.as_u64()?);
    let warning = s.get("warning").and_then(Value::as_str);
    // (more files than are counted)
    if let Some(why) = warning.filter(|_| used == u64::MAX) {
        return Some((clip(&crate::engine_words::said(l, why), 200), true));
    }
    let percent = u128::from(used)
        .saturating_mul(100)
        .checked_div(u128::from(quota))
        .unwrap_or(100);
    let (used, quota) = (fmt_bytes(used, l), fmt_bytes(quota, l));
    let said = crate::tr!(
        l,
        "{used} of {quota} ({percent}%)",
        "{used} sur {quota} ({percent} %)",
        used,
        quota,
        percent
    );
    Some((said, warning.is_some()))
}

/// A file's format badge: the file icon with its format written under it (never colour alone).
fn format_badge(ui: &Ui, c: egui::Pos2, name: &str, t: &Tokens, ink: egui::Color32) {
    let p = ui.painter();
    icons::paint(
        p,
        Rect::from_center_size(c - vec2(0.0, 5.0), vec2(22.0, 22.0)),
        Icon::File,
        ink,
        false,
    );
    let f = format_of(name);
    if !f.is_empty() {
        let r = Rect::from_center_size(c + vec2(0.0, 11.0), vec2(30.0, 12.0));
        p.rect_filled(r, CornerRadius::same(3), t.selected);
        p.text(r.center(), Align2::CENTER_CENTER, f, theme::bold(9.0), t.text);
    }
}

/// A small icon button with its label for the accessibility tree and as tooltip.
fn icon_button(ui: &mut Ui, rect: Rect, icon: Icon, label: &str, t: &Tokens) -> bool {
    let r = ui.allocate_rect(rect, Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    if r.hovered() {
        ui.painter().rect_filled(r.rect, CornerRadius::same(3), t.hover);
    }
    icons::paint(
        ui.painter(),
        Rect::from_center_size(r.rect.center(), vec2(14.0, 14.0)),
        icon,
        t.text_dim,
        false,
    );
    r.on_hover_text(label).clicked()
}

/// The recent files whose name or folder matches `query`.
pub fn matching(recent: &[Recent], query: &str) -> Vec<Recent> {
    let q = bicraft_env::letters::searched(query.trim());
    recent
        .iter()
        .filter(|r| q.is_empty() || bicraft_env::letters::searched(&r.path).contains(&q))
        .cloned()
        .collect()
}

/// The recent files of this shell: workspace files of its workspace in the browser, paths on the
/// desktop.
fn shell_recent(app: &App) -> Vec<Recent> {
    let ws = app.shell.workspace.clone();
    app.prefs.recent.iter().filter(|r| r.ws == ws).cloned().collect()
}

/// Recent files matching `query`, at most `limit` rows: format badge, name over folder, the date
/// last opened, pin and "Remove from Recent" buttons. Opening one is the user's explicit choice.
fn recent_list(app: &mut App, ui: &mut Ui, query: &str, limit: usize) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let all = shell_recent(app);
    if all.is_empty() {
        dim(
            ui,
            l.t(
                "Files you open show up here. Use Open to find one.",
                "Les fichiers ouverts apparaissent ici. Utilisez Ouvrir pour en trouver un.",
            ),
        );
        return;
    }
    let list = matching(&all, query);
    if list.is_empty() {
        dim(
            ui,
            &crate::tr!(
                l,
                "No recent file matches “{query}”.",
                "Aucun fichier récent ne correspond à “{query}”.",
                query = clip(query.trim(), 60)
            ),
        );
        return;
    }
    let width = ui.available_width().min(CONTENT_W);
    let total = list.len();
    for r in list.into_iter().take(limit) {
        let (name, folder) = split_path(&r.path);
        let (rect, resp) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(3), t.hover);
        }
        let right = rect.right().min(ui.clip_rect().right() - 6.0);
        {
            let p = ui.painter();
            format_badge(ui, pos2(rect.left() + 20.0, rect.center().y), &name, &t, t.text);
            let text_clip = Rect::from_min_max(
                pos2(rect.left() + 42.0, rect.top()),
                pos2(right - 160.0, rect.bottom()),
            );
            let pc = p.with_clip_rect(text_clip.intersect(ui.clip_rect()));
            pc.text(
                pos2(rect.left() + 44.0, rect.center().y - 8.0),
                Align2::LEFT_CENTER,
                clip(&name, 120),
                theme::font(13.0),
                t.text,
            );
            pc.text(
                pos2(rect.left() + 44.0, rect.center().y + 9.0),
                Align2::LEFT_CENTER,
                clip(&folder, 200),
                theme::font(11.0),
                t.text_dim,
            );
            p.text(
                pos2(right - 72.0, rect.center().y),
                Align2::RIGHT_CENTER,
                fmt_date(r.opened),
                theme::font(11.0),
                t.text_dim,
            );
        }
        let resp = resp.on_hover_text(&r.path);
        let (pin_label, unpin) = if r.pinned {
            (l.t("Unpin", "Désépingler"), true)
        } else {
            (l.t("Pin to the list", "Épingler"), false)
        };
        let pin_rect = Rect::from_min_max(
            pos2(right - 64.0, rect.top() + 9.0),
            pos2(right - 38.0, rect.bottom() - 9.0),
        );
        if unpin {
            ui.painter()
                .rect_filled(pin_rect, CornerRadius::same(3), t.accent_soft);
        }
        if icon_button(ui, pin_rect, Icon::Pin, pin_label, &t) {
            app.prefs.toggle_pin(&r);
            app.save_prefs();
        }
        let x_rect = Rect::from_min_max(
            pos2(right - 32.0, rect.top() + 9.0),
            pos2(right - 6.0, rect.bottom() - 9.0),
        );
        if icon_button(
            ui,
            x_rect,
            Icon::Close,
            l.t("Remove from Recent", "Supprimer de la liste"),
            &t,
        ) {
            app.prefs.remove_recent(&r);
            app.save_prefs();
        } else if resp.clicked() {
            app.open_recent(&r);
        }
    }
    if total > limit && limit >= MAX_LIST_ROWS {
        dim(
            ui,
            &crate::tr!(
                l,
                "{count} more: refine the search",
                "{count} de plus : affinez la recherche",
                count = total - limit
            ),
        );
    }
}

/// A row of a page's own list on the left (Open's places, Export's tasks).
fn place_row(ui: &mut Ui, icon: Icon, label: &str, selected: bool, width: f32) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
    widgets::is_tab(&resp, selected, label);
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, CornerRadius::same(4), t.selected);
        p.rect_stroke(
            rect,
            CornerRadius::same(4),
            Stroke::new(1.0, t.border),
            StrokeKind::Inside,
        );
    } else if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(4), t.hover);
    }
    icons::paint(
        p,
        Rect::from_center_size(pos2(rect.left() + 22.0, rect.center().y), vec2(22.0, 22.0)),
        icon,
        t.text,
        false,
    );
    let pc = p.with_clip_rect(rect.shrink(2.0));
    pc.text(
        pos2(rect.left() + 44.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        theme::font(13.0),
        t.text,
    );
    resp
}

/// A large square command button.
fn square_button(ui: &mut Ui, icon: Icon, label: &str, enabled: bool) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(
        vec2(96.0, 80.0),
        if enabled { Sense::click() } else { Sense::hover() },
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let p = ui.painter();
    let hot = resp.hovered() && enabled;
    p.rect_filled(rect, CornerRadius::same(4), if hot { t.hover } else { t.card });
    p.rect_stroke(
        rect,
        CornerRadius::same(4),
        Stroke::new(1.0, if hot { t.ring } else { t.border }),
        StrokeKind::Inside,
    );
    icons::paint(
        p,
        Rect::from_center_size(pos2(rect.center().x, rect.top() + 26.0), vec2(26.0, 26.0)),
        icon,
        t.text,
        !enabled,
    );
    let ink = if enabled { t.text } else { t.disabled };
    let galley = p.layout(label.to_string(), theme::font(12.0), ink, rect.width() - 8.0);
    p.galley(
        pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 46.0),
        galley,
        ink,
    );
    resp
}

/// A square button with its title and description beside it.
fn task_row(ui: &mut Ui, icon: Icon, button: &str, title: &str, detail: &str, enabled: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let mut clicked = false;
    ui.horizontal_top(|ui| {
        clicked = square_button(ui, icon, button, enabled)
            .why(enabled, if detail.is_empty() { title } else { detail })
            .clicked();
        ui.add_space(12.0);
        ui.vertical(|ui| {
            ui.add_space(4.0);
            // wrapped in a narrow window
            ui.set_max_width(ui.available_width().max(80.0));
            ui.label(RichText::new(title).font(theme::font(15.0)).color(t.text));
            if !detail.is_empty() {
                dim(ui, detail);
            }
        });
    });
    ui.add_space(14.0);
    clicked
}

/// A tile of Home's New row: a blank page drawn in code over its name.
fn new_tile(ui: &mut Ui, label: &str, template: bool) -> egui::Response {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(176.0, 134.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, CornerRadius::same(4), t.hover);
    }
    let thumb = Rect::from_min_size(rect.min + vec2(8.0, 10.0), vec2(160.0, 90.0));
    p.rect_filled(thumb, CornerRadius::same(2), egui::Color32::WHITE);
    p.rect_stroke(
        thumb,
        CornerRadius::same(2),
        Stroke::new(1.0, t.border),
        StrokeKind::Inside,
    );
    if template {
        // a page with a few visuals sketched in the brand colours
        for (i, c) in [icons::TEAL, icons::AMBER, theme::DARK_AMBER].iter().enumerate() {
            let x = thumb.left() + 20.0 + i as f32 * 22.0;
            let h = 20.0 + i as f32 * 14.0;
            p.rect_filled(
                Rect::from_min_max(
                    pos2(x, thumb.bottom() - 12.0 - h),
                    pos2(x + 14.0, thumb.bottom() - 12.0),
                ),
                CornerRadius::same(1),
                *c,
            );
        }
        p.rect_stroke(
            Rect::from_min_size(thumb.min + vec2(96.0, 14.0), vec2(48.0, 28.0)),
            CornerRadius::same(2),
            Stroke::new(1.0, egui::Color32::from_gray(190)),
            StrokeKind::Inside,
        );
    } else {
        icons::paint(
            p,
            Rect::from_center_size(thumb.center(), vec2(24.0, 24.0)),
            Icon::Plus,
            egui::Color32::from_gray(120),
            false,
        );
    }
    if resp.hovered() {
        p.rect_stroke(
            thumb,
            CornerRadius::same(2),
            Stroke::new(2.0, t.ring),
            StrokeKind::Outside,
        );
    }
    let galley = p.layout(label.to_string(), theme::font(12.0), t.text, rect.width() - 8.0);
    p.galley(
        pos2(rect.center().x - galley.size().x / 2.0, thumb.bottom() + 8.0),
        galley,
        t.text,
    );
    resp
}

// ---------------------------------------------------------------- pages

/// Where settings live when it is not the user's own folders: the portable mode (in Options), or
/// why it is off (on the start screen too).
pub(crate) fn placement_line(p: &bicraft_env::Placement, l: Lang) -> Option<String> {
    match p {
        bicraft_env::Placement::PerUser => None,
        bicraft_env::Placement::Portable { root } => Some(crate::tr!(
            l,
            "Portable mode: settings and state are kept in {folder}.",
            "Mode portable : paramètres et état sont conservés dans {folder}.",
            folder = root.display()
        )),
        bicraft_env::Placement::PortableUnwritable { root } => Some(crate::tr!(
            l,
            "Portable mode is off: {folder} cannot be written, so settings are kept in this user's folders.",
            "Mode portable désactivé : {folder} n'est pas accessible en écriture, les paramètres sont donc conservés dans les dossiers de cet utilisateur.",
            folder = root.display()
        )),
    }
}

/// A row of a page's own list: its icon, its words, whether what it opens is shown, and its tooltip.
struct ListRow<'a> {
    icon: Icon,
    text: &'a str,
    on: bool,
    tip: Option<&'a str>,
}

/// The least room for what stands beside a page's list.
const BESIDE_LIST: f32 = 320.0;

/// A page's own list, named `name`, at the left of `body`; folded into one drop-down over it where both do
/// not fit. The row picked.
fn with_list(
    ui: &mut Ui,
    name: &str,
    width: f32,
    rows: &[ListRow<'_>],
    body: impl FnOnce(&mut Ui),
) -> Option<usize> {
    let mut picked = None;
    if ui.available_width() < width + 35.0 + BESIDE_LIST {
        let now = rows.iter().find(|r| r.on).map_or(name, |r| r.text);
        egui::ComboBox::from_id_salt("bicraft-backstage-list")
            .selected_text(now)
            .width((ui.available_width() - 8.0).clamp(60.0, width))
            .show_ui(ui, |ui| {
                for (i, r) in rows.iter().enumerate() {
                    if ui.selectable_label(r.on, r.text).clicked() {
                        picked = Some(i);
                    }
                }
            })
            .response
            .accessible_name(name);
        ui.add_space(16.0);
        body(ui);
        return picked;
    }
    let t = Tokens::get(ui.ctx());
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(width + 10.0);
            for (i, r) in rows.iter().enumerate() {
                let resp = place_row(ui, r.icon, r.text, r.on, width);
                let resp = match r.tip {
                    Some(tip) => resp.on_hover_text(tip),
                    None => resp,
                };
                if resp.clicked() {
                    picked = Some(i);
                }
            }
        });
        let h = ui.available_height().max(320.0);
        let (r, _) = ui.allocate_exact_size(vec2(1.0, h), Sense::hover());
        ui.painter()
            .line_segment([r.center_top(), r.center_bottom()], Stroke::new(1.0, t.separator));
        ui.add_space(24.0);
        ui.vertical(body);
    });
    picked
}

/// The interface's language: its name and the list ([`language::picker`]).
fn language_row(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let (system, kept) = (Lang::from_tag(&app.system_tag), app.prefs.language.clone());
    let r = ui.scope(|ui| {
        ui.horizontal(|ui| {
            let name = ui.label(RichText::new(l.t("Language", "Langue")).color(t.text));
            language::picker(ui, "bicraft-start-language", &name, l, &kept, system)
        })
        .inner
    });
    if let (_, Some(tag)) = r.inner {
        app.set_language(&tag);
    }
}

/// Home: the BIcraft mark, New (a blank PBIP project, or one from a template report), Open and
/// Connect, the recent files with a search box, then the built-in report templates. The same page is the start screen.
fn home(app: &mut App, ui: &mut Ui, bs: &mut Backstage, out: &mut Outcome) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let caps = app.shell.caps;
    // the language beside the mark, or under it in a narrow window
    let beside = ui.available_width() > 520.0;
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::hover());
        theme::paint_logo(ui.painter(), r);
        ui.add_space(6.0);
        ui.label(RichText::new("BIcraft").font(theme::bold(26.0)).color(t.text));
        if !beside {
            return;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // laid out from the right: the list, then its name on its left
            language_row(app, ui);
        });
    });
    if !beside {
        language_row(app, ui);
    }
    // only what goes wrong: where a portable copy keeps its settings is in Options
    if matches!(
        app.shell.placement,
        bicraft_env::Placement::PortableUnwritable { .. }
    ) && let Some(line) = placement_line(&app.shell.placement, l)
    {
        dim(ui, &line);
    }
    ui.add_space(18.0);
    heading(ui, l.t("New", "Nouveau"));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        if new_tile(ui, l.t("Blank report", "Rapport vide"), false).clicked() {
            bs.template = None;
            bs.new_name = Some(l.t("Report", "Rapport").to_string());
            bs.new_name_focus = true;
        }
        // a template report (.pbit) needs the Open dialog to pick it
        if caps.open_files && app.shell.pick_file.is_some() {
            let go = new_tile(
                ui,
                l.t("From a template (.pbit)…", "À partir d'un modèle (.pbit)…"),
                true,
            )
            .clicked();
            if let Some(p) = app.pick_file_at(egui::Id::unique("backstage.template"), go) {
                let name = split_path(&p.display().to_string()).0;
                let stem = name
                    .rsplit_once('.')
                    .map_or(name.as_str(), |(s, _)| s)
                    .to_string();
                bs.template = Some(p);
                bs.new_name = Some(stem);
                bs.new_name_focus = true;
            }
        }
    });
    ui.add_space(14.0);
    if caps.open_files || caps.connect {
        ui.horizontal(|ui| {
            if caps.open_files
                && widgets::primary(ui, l.t("Open a file…", "Ouvrir un fichier…"), true, "").clicked()
            {
                app.pick_and_open();
            }
            if caps.connect
                && ui
                    .button(l.t("Connect to server…", "Se connecter à un serveur…"))
                    .clicked()
            {
                app.connect = Some(app.connect_form(None));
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
        ui.add_space(18.0);
    }
    crate::recovery::home_section(app, ui);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(l.t("Recent", "Récents"))
                .font(theme::bold(16.0))
                .color(t.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            search(
                ui,
                &mut bs.query,
                l.t("Search for a file", "Rechercher un fichier"),
                280.0,
            );
        });
    });
    ui.add_space(6.0);
    let q = bs.query.clone();
    recent_list(app, ui, &q, HOME_RECENT);
    if shell_recent(app).len() > HOME_RECENT {
        ui.add_space(6.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            if arrow_link(ui, l.t("More files", "Plus de fichiers")) {
                out.page = Some(Page::Open);
            }
        });
    }
    // the built-in report templates come last: recovery and the recent files stay in view
    ui.add_space(18.0);
    crate::template_gallery::section(app, ui, &mut bs.template_category);
}

/// Open: Recent, Browse and Servers on the left; the chosen place on the right. The desktop's
/// Browse is the Open dialog; the browser's lists the files of the server workspace.
fn open_page(app: &mut App, ui: &mut Ui, bs: &mut Backstage) {
    let l = app.lang;
    let caps = app.shell.caps;
    let workspace = app.workspace();
    let browse_tip = if workspace.is_some() {
        l.t(
            "The files of the server workspace",
            "Les fichiers de l'espace de travail du serveur",
        )
    } else {
        l.t(
            "Open a file from a folder (Ctrl+O)",
            "Ouvrir un fichier d'un dossier (Ctrl+O)",
        )
    };
    let browse_tip = crate::chord_label::label(browse_tip, ui.ctx().os());
    let places = [
        (Place::Recent, Icon::File, l.t("Recent", "Récents"), None, true),
        (
            Place::Browse,
            Icon::Folder,
            l.t("Browse", "Parcourir"),
            Some(browse_tip.as_str()),
            caps.open_files || workspace.is_some(),
        ),
        (
            Place::Servers,
            Icon::Server,
            l.t("Servers", "Serveurs"),
            None,
            caps.connect,
        ),
    ];
    let places: Vec<_> = places.into_iter().filter(|p| p.4).collect();
    let rows: Vec<ListRow<'_>> = places
        .iter()
        .map(|(place, icon, text, tip, _)| ListRow {
            icon: *icon,
            text,
            on: bs.place == *place,
            tip: *tip,
        })
        .collect();
    let picked = with_list(
        ui,
        l.t("Where to open from", "D'où ouvrir"),
        220.0,
        &rows,
        |ui| match bs.place {
            Place::Recent => {
                search(
                    ui,
                    &mut bs.query,
                    l.t("Search for a file", "Rechercher un fichier"),
                    380.0,
                );
                ui.add_space(12.0);
                heading(ui, l.t("Recent files", "Fichiers récents"));
                let q = bs.query.clone();
                recent_list(app, ui, &q, MAX_LIST_ROWS);
            }
            Place::Browse => browse(app, ui, bs),
            Place::Servers => servers(app, ui),
        },
    );
    match picked.and_then(|i| places.get(i)).map(|p| p.0) {
        Some(Place::Browse) if workspace.is_none() => app.pick_and_open(),
        Some(Place::Browse) => {
            bs.place = Place::Browse;
            app.list_files();
        }
        Some(place) => bs.place = place,
        None => {}
    }
}

/// The reports of a workspace, for a reader whose view shows none yet (nobody has opened one on the
/// server): the viewer has no File view to look for them in.
pub fn reader_files(app: &mut App, ui: &mut Ui) {
    let mut bs = match app.cmd.reader_files.take() {
        Some(b) => b,
        None => {
            app.list_files();
            Box::new(Backstage::browse())
        }
    };
    egui::Frame::NONE
        .inner_margin(egui::Margin::symmetric(40, 28))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("bicraft-reader-files")
                .auto_shrink([false, false])
                .show(ui, |ui| browse(app, ui, &mut bs));
        });
    app.cmd.reader_files = Some(bs);
}

/// The browser's Browse: the server workspace's files (Power BI files first), with a search box.
fn browse(app: &mut App, ui: &mut Ui, bs: &mut Backstage) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.horizontal(|ui| {
        search(
            ui,
            &mut bs.query,
            l.t("Search for a file", "Rechercher un fichier"),
            320.0,
        );
        if ui.button(l.t("Refresh", "Actualiser")).clicked() {
            app.list_files();
        }
    });
    ui.add_space(12.0);
    heading(ui, l.t("Workspace files", "Fichiers de l'espace de travail"));
    let files = match &app.files {
        None => {
            ui.spinner();
            return;
        }
        Some(Err(e)) => {
            ui.label(RichText::new(format!("✕ {}", clip(e, 300))).color(t.err));
            return;
        }
        Some(Ok(f)) => f.clone(),
    };
    let q = bicraft_env::letters::searched(bs.query.trim());
    let mut list: Vec<_> = files
        .into_iter()
        .filter(|f| !format_of(&f.path).is_empty() && format_of(&f.path) != "PNG")
        .filter(|f| q.is_empty() || bicraft_env::letters::searched(&f.path).contains(&q))
        .collect();
    list.sort_by_key(|f| f.path.to_lowercase());
    if list.is_empty() {
        dim(ui, l.t("No Power BI file here.", "Aucun fichier Power BI ici."));
        return;
    }
    let width = ui.available_width().min(CONTENT_W);
    let total = list.len();
    for f in list.into_iter().take(MAX_LIST_ROWS) {
        let (name, folder) = split_path(&f.path);
        let (rect, resp) = ui.allocate_exact_size(vec2(width, 44.0), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
        if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(3), t.hover);
        }
        format_badge(ui, pos2(rect.left() + 20.0, rect.center().y), &name, &t, t.text);
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.text(
            pos2(rect.left() + 44.0, rect.center().y - 8.0),
            Align2::LEFT_CENTER,
            clip(&name, 120),
            theme::font(13.0),
            t.text,
        );
        p.text(
            pos2(rect.left() + 44.0, rect.center().y + 9.0),
            Align2::LEFT_CENTER,
            clip(&folder, 200),
            theme::font(11.0),
            t.text_dim,
        );
        let size = f.size.map(|n| fmt_bytes(n, l)).unwrap_or_default();
        let date = f.modified.get(..10).unwrap_or("").to_string();
        p.text(
            pos2(rect.right() - 8.0, rect.center().y),
            Align2::RIGHT_CENTER,
            format!("{date}   {size}"),
            theme::font(11.0),
            t.text_dim,
        );
        if resp.on_hover_text(&f.path).clicked() {
            app.open_ws_file(&f.path);
        }
    }
    if total > MAX_LIST_ROWS {
        dim(
            ui,
            &crate::tr!(
                l,
                "{count} more: refine the search",
                "{count} de plus : affinez la recherche",
                count = total - MAX_LIST_ROWS
            ),
        );
    }
}

/// The desktop's Servers: the remembered servers and Connect.
fn servers(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    if widgets::primary(
        ui,
        l.t("Connect to server…", "Se connecter à un serveur…"),
        true,
        "",
    )
    .clicked()
    {
        app.connect = Some(app.connect_form(None));
    }
    ui.add_space(12.0);
    heading(ui, l.t("Recent servers", "Serveurs récents"));
    if app.prefs.servers.is_empty() {
        dim(
            ui,
            l.t(
                "Servers you connect to show up here.",
                "Les serveurs auxquels vous vous connectez apparaissent ici.",
            ),
        );
    }
    let width = ui.available_width().min(CONTENT_W);
    for (u, w) in app.prefs.servers.clone() {
        let label = format!("{w} · {}", crate::source::host_of(&u));
        if place_row(ui, Icon::Server, &label, false, width)
            .on_hover_text(&u)
            .clicked()
        {
            app.connect = Some(app.connect_form(Some((u, w))));
        }
    }
}

/// The sum of the part sizes `file.inspect` lists for a package (uncompressed).
fn package_size(inspect: &Value) -> Option<u64> {
    let parts = inspect.pointer("/details/inventory/parts")?.as_array()?;
    Some(
        parts
            .iter()
            .filter_map(|p| p.get("bytes").and_then(Value::as_u64))
            .fold(0u64, u64::saturating_add),
    )
}

/// What a command of the Info page does, in the interface's language.
fn info_detail(id: &str, l: Lang) -> Option<&'static str> {
    Some(match id {
        "model.new" => l.t(
            "Start with an empty model",
            "Commencer avec un modèle vide",
        ),
        "objects.import" => l.t(
            "Copy measures, tables, pages or the theme of another file into this one",
            "Copier dans ce fichier des mesures, des tables, des pages ou le thème d'un autre fichier",
        ),
        "about.licenses" => l.t(
            "The licence of BIcraft and of the software it contains",
            "La licence de BIcraft et des logiciels qu'il contient",
        ),
        DIAGNOSTICS => l.t(
            "The version, the system and what is open, to paste in a bug report; no path or name",
            "La version, le système et ce qui est ouvert, à coller dans un rapport de bogue ; ni chemin ni nom",
        ),
        _ => return None,
    })
}

/// Info: the format, size, revision, counts, validation summary and unsaved state of the open
/// document, from its snapshot and `file.inspect`.
fn info(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    app.inspect_if_needed();
    let Some(loaded) = app.loaded.clone() else {
        ui.spinner();
        return;
    };
    let snap = &loaded.snap;
    let path = snap.pointer("/source/path").and_then(Value::as_str).unwrap_or("");
    let (name, folder) = split_path(path);
    let fmt = snap
        .pointer("/source/format")
        .and_then(Value::as_str)
        .map(|f| f.split('-').next().unwrap_or(f).to_uppercase())
        .unwrap_or_else(|| "—".into());
    let tables = snap.pointer("/model/tables").and_then(Value::as_array);
    let count = |k: &str| -> usize {
        tables
            .into_iter()
            .flatten()
            .map(|tb| tb.get(k).and_then(Value::as_array).map_or(0, Vec::len))
            .fold(0usize, usize::saturating_add)
    };
    let pages = snap.pointer("/report/pages").and_then(Value::as_array);
    let visuals: usize = pages
        .into_iter()
        .flatten()
        .map(|p| p.get("visuals").and_then(Value::as_array).map_or(0, Vec::len))
        .fold(0usize, usize::saturating_add);
    let dirty = |k: &str| snap.pointer(&format!("/dirty/{k}")).and_then(Value::as_bool) == Some(true);
    let size = app
        .info
        .as_ref()
        .and_then(|r| r.as_ref().ok())
        .and_then(package_size)
        .map(|n| fmt_bytes(n, l))
        .unwrap_or_else(|| "—".into());
    // the properties beside the actions, or under them in a narrow window
    let layout = if ui.available_width() < 640.0 {
        egui::Layout::top_down(egui::Align::Min)
    } else {
        egui::Layout::left_to_right(egui::Align::Min)
    };
    ui.with_layout(layout, |ui| {
        ui.vertical(|ui| {
            ui.set_width(420.0_f32.min(ui.available_width()));
            ui.label(
                RichText::new(clip(if name.is_empty() { "—" } else { &name }, 80)).font(theme::bold(18.0)),
            );
            dim(ui, &clip(&folder, 160));
            ui.add_space(14.0);
            let v = snap.get("validation").cloned().unwrap_or(Value::Null);
            let n = |p: &str| v.pointer(p).and_then(Value::as_u64).unwrap_or(0);
            let (bad, e, w) = (
                n("/model/invalid_count"),
                n("/report/error_count"),
                n("/report/warning_count"),
            );
            let (mark, color, text) = if bad > 0 || e > 0 {
                (
                    "✕",
                    t.err,
                    l.t("This file has problems", "Ce fichier a des problèmes"),
                )
            } else if w > 0 {
                (
                    "⚠",
                    t.warn,
                    l.t("This file has warnings", "Ce fichier a des avertissements"),
                )
            } else {
                ("✓", t.ok, l.t("No problem found", "Aucun problème trouvé"))
            };
            // a file just opened is checked after its first page is drawn
            let (title, detail) = if crate::control::unchecked(snap) {
                (l.t("Checking…", "Vérification…").to_string(), String::new())
            } else {
                let found = [
                    crate::trn!(
                        l,
                        bad,
                        ["{n} invalid model object", "{n} invalid model objects"],
                        [
                            "{n} objet du modèle non valide",
                            "{n} objets du modèle non valides"
                        ]
                    ),
                    crate::trn!(
                        l,
                        e,
                        ["{n} report error", "{n} report errors"],
                        ["{n} erreur du rapport", "{n} erreurs du rapport"]
                    ),
                    crate::trn!(
                        l,
                        w,
                        ["{n} warning", "{n} warnings"],
                        ["{n} avertissement", "{n} avertissements"]
                    ),
                ]
                .join(" · ");
                (format!("{mark} {text}"), found)
            };
            if task_row(
                ui,
                Icon::Validate,
                l.t("Check the file", "Vérifier le fichier"),
                &title,
                &detail,
                true,
            ) {
                app.show_tab(crate::app::Tab::Validation);
                app.close_backstage_now = true;
            }
            let _ = color;
            let unsaved = dirty("model") || dirty("report");
            if task_row(
                ui,
                Icon::Save,
                l.t("Save", "Enregistrer"),
                if unsaved {
                    l.t("● Unsaved changes", "● Modifications non enregistrées")
                } else {
                    l.t(
                        "All changes are saved",
                        "Toutes les modifications sont enregistrées",
                    )
                },
                match (dirty("model"), dirty("report")) {
                    (true, true) => l.t(
                        "The model and the report have edits.",
                        "Le modèle et le rapport ont des modifications.",
                    ),
                    (true, false) => l.t("The model has edits.", "Le modèle a des modifications."),
                    (false, true) => l.t("The report has edits.", "Le rapport a des modifications."),
                    _ => "",
                },
                unsaved,
            ) {
                app.save();
            }
            let notes = crate::import_notes::count(app);
            if notes > 0
                && task_row(
                    ui,
                    Icon::Info,
                    l.t("Import notes", "Notes d'import"),
                    &crate::import_notes::label(notes, l),
                    l.t(
                        "What was left out or changed when the file was read",
                        "Ce qui a été omis ou modifié à la lecture du fichier",
                    ),
                    true,
                )
            {
                app.cmd.import_notes.open = true;
                app.close_backstage_now = true;
            }
            let reload = l.t("Reload the file", "Recharger le fichier");
            let detail = if unsaved {
                l.t(
                    "Read it again; the unsaved changes are lost",
                    "Le relire ; les modifications non enregistrées sont perdues",
                )
            } else {
                l.t(
                    "Read it again, as it is now",
                    "Le relire, tel qu'il est maintenant",
                )
            };
            if task_row(ui, Icon::Reload, reload, reload, detail, true) {
                app.reload();
                app.close_backstage_now = true;
            }
            // the File tab's other commands (the registry's File > File, Import, About)
            for id in INFO_COMMANDS {
                let Some(c) = crate::registry::find(id) else {
                    continue;
                };
                let st = crate::ribbon::state(app, id);
                let detail = match &st {
                    Ok(()) => info_detail(id, l).unwrap_or(c.label).to_string(),
                    Err(why) => crate::tr!(l, "Unavailable: {why}", "Indisponible : {why}", why),
                };
                if task_row(
                    ui,
                    c.icon(),
                    c.text(l),
                    c.text(l),
                    &clip(&detail, 120),
                    st.is_ok(),
                ) {
                    let p = crate::ribbon::prefill(app, c, None);
                    crate::ribbon::invoke(app, id, p);
                    app.close_backstage_now = true;
                }
            }
            crate::recovery::info_section(app, ui);
        });
        ui.add_space(24.0);
        ui.vertical(|ui| {
            heading(ui, l.t("Properties", "Propriétés"));
            egui::Grid::new("bicraft-info-props")
                .num_columns(2)
                .spacing(vec2(24.0, 6.0))
                .show(ui, |ui| {
                    let mut rows: Vec<(&str, String)> = vec![
                        (l.t("Format", "Format"), fmt.clone()),
                        (l.t("Size", "Taille"), size.clone()),
                        (
                            l.t("Revision", "Révision"),
                            snap.get("revision")
                                .and_then(Value::as_u64)
                                .unwrap_or(0)
                                .to_string(),
                        ),
                        (l.t("Tables", "Tables"), tables.map_or(0, Vec::len).to_string()),
                        (l.t("Columns", "Colonnes"), count("columns").to_string()),
                        (l.t("Measures", "Mesures"), count("measures").to_string()),
                        (l.t("Pages", "Pages"), pages.map_or(0, Vec::len).to_string()),
                        (l.t("Visuals", "Visuels"), visuals.to_string()),
                    ];
                    if let Some((said, _)) = storage(snap, l) {
                        rows.push((l.t("Workspace storage", "Stockage de l'espace de travail"), said));
                    }
                    for (k, v) in rows {
                        ui.label(RichText::new(k).color(t.text_dim));
                        ui.label(v);
                        ui.end_row();
                    }
                });
            if let Some(Err(e)) = &app.info {
                ui.add_space(8.0);
                dim(ui, &clip(e, 300));
            }
        });
    });
}

/// Copy diagnostics: runs `about.diagnostics`; its answer goes to the clipboard.
pub fn copy_diagnostics(app: &mut App) {
    app.run(
        crate::actions::Call {
            id: DIAGNOSTICS,
            params: serde_json::json!({}),
        },
        Then::Diagnostics,
    );
}

/// The lines the app adds to the engine's: which shell, the UI language, the theme.
pub fn app_lines(app: &App) -> String {
    let shell = if app.caps().reserved_keys {
        "browser"
    } else {
        "desktop"
    };
    let lang = match app.lang {
        Lang::En => "English",
        Lang::Fr => "French",
        l => l.tag(),
    };
    format!(
        "App: {shell} · UI language: {lang} · Theme: {}",
        app.prefs.theme.name()
    )
}

/// `about.diagnostics`' answer: its text and the app's lines to the clipboard, said in the
/// status bar.
pub fn diagnostics_answer(app: &mut App, r: Result<Value, String>) {
    let l = app.lang;
    match r {
        Ok(v) => {
            let engine = v.get("text").and_then(Value::as_str).unwrap_or_default();
            app.copy_out = Some(format!("{engine}\n{}", app_lines(app)));
            app.status = l
                .t(
                    "Diagnostics copied: paste them in your report.",
                    "Diagnostics copiés : collez-les dans votre signalement.",
                )
                .to_string();
        }
        Err(e) => app.error = Some(e),
    }
}

/// The target of an Export task: the Save dialog on the desktop; a workspace-relative name typed
/// in the browser (`bs.target`).
fn target(app: &App, bs: &mut Backstage, ui: &mut Ui, default: &str, exts: &[&str]) -> Option<String> {
    let l = app.lang;
    if app.shell.pick_save.is_some() {
        let go = widgets::primary(ui, l.t("Choose where…", "Choisir où…"), true, "").clicked();
        // the dialog answers on this frame or a later one: the task, drawn every frame, takes it
        let key = egui::Id::unique(("backstage.target", bs.task.id()));
        return app
            .pick_save_at(key, go, l.t("Save as", "Enregistrer sous"), default, exts)
            .map(|p| p.display().to_string());
    }
    if bs.target.is_empty() {
        bs.target = default.to_string();
    }
    let mut go = false;
    ui.horizontal_wrapped(|ui| {
        let name = ui.label(l.t("File name", "Nom du fichier")).id;
        let r = ui
            .add(
                crate::text_box::TextEdit::singleline(&mut bs.target)
                    .char_limit(300)
                    .desired_width(ui.available_width().clamp(120.0, 300.0)),
            )
            .labelled_by(name);
        if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            go = true;
        }
        let ok = crate::remote::safe_relative(bs.target.trim());
        if widgets::primary(
            ui,
            l.t("Run", "Exécuter"),
            ok,
            l.t(
                "A workspace-relative name",
                "Un nom relatif à l'espace de travail",
            ),
        )
        .clicked()
        {
            go = true;
        }
    });
    let t = bs.target.trim().to_string();
    (go && crate::remote::safe_relative(&t)).then_some(t)
}

/// The suggested name of an export target: the open file's stem with `ext`.
fn default_name(path: &str, ext: &str, suffix: &str) -> String {
    let (name, _) = split_path(path);
    let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
    let stem = if stem.is_empty() { "report" } else { stem };
    format!("{stem}{suffix}.{ext}")
}

/// Export: Save As, Convert (PBIX, PBIT, PBIP), Render the page to PNG, Compare with
/// another file; each runs its engine command and shows its output.
fn export(app: &mut App, ui: &mut Ui, bs: &mut Backstage) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let path = app.source_path();
    let dirty = app.loaded.as_ref().is_some_and(|x| {
        ["model", "report", "queries"]
            .iter()
            .any(|k| x.snap.pointer(&format!("/dirty/{k}")).and_then(Value::as_bool) == Some(true))
    });
    let commands: Vec<_> = EXPORT_COMMANDS
        .iter()
        .filter(|id| crate::ribbon::state(app, id).is_ok())
        .filter_map(|id| crate::registry::find(id))
        .collect();
    let tasks = Task::ALL.iter().map(|task| ListRow {
        icon: task.icon(),
        text: task.label(l),
        on: bs.task == *task,
        tip: None,
    });
    let rows: Vec<ListRow<'_>> = tasks
        .chain(commands.iter().map(|c| ListRow {
            icon: c.icon(),
            text: c.text(l),
            on: false,
            tip: None,
        }))
        .collect();
    let picked = with_list(ui, l.t("Export", "Exporter"), 280.0, &rows, |ui| {
        ui.label(RichText::new(bs.task.label(l)).font(theme::bold(16.0)));
        ui.add_space(8.0);
        match bs.task {
            Task::SaveAs => {
                dim(ui, l.t(
                        "Saves the model and the report, unsaved edits included, as a .pbix, .pbit, .pbip or .bim file: the type you choose. The new file becomes the open one.",
                        "Enregistre le modèle et le rapport, modifications comprises, en fichier .pbix, .pbit, .pbip ou .bim : le type que vous choisissez. Le nouveau fichier devient le fichier ouvert.",
                    ));
                ui.add_space(8.0);
                let ext = path
                    .rsplit_once('.')
                    .map_or("pbip", |(_, e)| e)
                    .to_ascii_lowercase();
                let ext = if ["pbix", "pbit", "pbip", "bim"].contains(&ext.as_str()) {
                    ext
                } else {
                    "pbip".into()
                };
                // a project is saved in one file to send it or to open it in Power BI Desktop
                let (ext, suffix) = if ext == "pbip" {
                    ("pbix".to_string(), "")
                } else {
                    (ext, " (copy)")
                };
                if let Some(to) = target(
                    app,
                    bs,
                    ui,
                    &default_name(&path, &ext, suffix),
                    &["pbix", "pbit", "pbip", "bim"],
                ) {
                    app.run(actions::file_save_as(&to), Then::Output(Task::SaveAs.id()));
                }
            }
            Task::Convert => {
                dim(ui, l.t(
                        "Writes the saved file in another format; the open file is not touched.",
                        "Écrit le fichier enregistré dans un autre format ; le fichier ouvert n'est pas modifié.",
                    ));
                if dirty {
                    ui.label(RichText::new(l.t(
                            "⚠ Unsaved edits are not in the saved file: save first.",
                            "⚠ Les modifications non enregistrées ne sont pas dans le fichier : enregistrez d'abord.",
                        )).color(t.warn));
                }
                ui.add_space(8.0);
                ui.horizontal_wrapped(|ui| {
                    for (id, _, label) in CONVERT_FORMATS {
                        if ui.selectable_label(bs.format == id, label).clicked() && bs.format != id {
                            bs.format = id;
                            bs.target.clear();
                        }
                    }
                });
                ui.add_space(6.0);
                let ext = CONVERT_FORMATS
                    .iter()
                    .find(|f| f.0 == bs.format)
                    .map_or("pbix", |f| f.1);
                let can = !path.is_empty();
                if !can {
                    dim(ui, l.t("Save the file first.", "Enregistrez d'abord le fichier."));
                } else if app.shell.view_exports {
                    // the browser on a server: the server converts the saved file, the browser downloads it
                    if download_button(app, ui, l.t(
                            "Converts the saved file and downloads it (a project as a ZIP of its folder)",
                            "Convertit le fichier enregistré et le télécharge (un projet en ZIP de son dossier)",
                        )) {
                            let action = actions::view_export_convert(bs.format);
                            app.export_view("file.convert", action, Task::Convert.id());
                        }
                } else if let Some(to) = target(app, bs, ui, &default_name(&path, ext, ""), &[ext]) {
                    let fmt = bs.format;
                    app.run(
                        actions::file_convert(&path, &to, fmt),
                        Then::Output(Task::Convert.id()),
                    );
                }
            }
            Task::Redact => redact(app, ui, bs, &path, dirty),
            Task::Document => document(app, ui, bs, &path),
            Task::Render => {
                let names = app.page_names();
                let page = names.get(app.active_page()).cloned();
                match page {
                    None => dim(
                        ui,
                        l.t(
                            "This file has no report page.",
                            "Ce fichier n'a pas de page de rapport.",
                        ),
                    ),
                    Some((name, label, _)) => {
                        dim(
                            ui,
                            &crate::tr!(
                                l,
                                "Draws the page shown: “{label}”.",
                                "Dessine la page affichée : “{label}”.",
                                label = clip(&label, 80)
                            ),
                        );
                        ui.add_space(8.0);
                        if app.shell.view_exports {
                            // the browser on a server: the page as this view shows it, downloaded
                            if download_button(
                                app,
                                ui,
                                l.t(
                                    "Draws the page as you see it and downloads the PNG",
                                    "Dessine la page telle que vous la voyez et télécharge le PNG",
                                ),
                            ) {
                                let mut a = actions::view_export_png(&name);
                                actions::put_scroll(&mut a, &app.scroll);
                                app.export_view("report.render", a, Task::Render.id());
                            }
                        } else {
                            let safe: String = label
                                .chars()
                                .map(|c| {
                                    if c.is_alphanumeric() || c == ' ' || c == '-' {
                                        c
                                    } else {
                                        '_'
                                    }
                                })
                                .take(60)
                                .collect();
                            let def = format!(
                                "{}.png",
                                if safe.trim().is_empty() {
                                    "page"
                                } else {
                                    safe.trim()
                                }
                            );
                            if let Some(to) = target(app, bs, ui, &def, &["png"]) {
                                let then = exported(app, Task::Render, &to);
                                let mut c = actions::report_render(&name, &to);
                                actions::put_scroll(&mut c.params, &app.scroll);
                                app.run(c, then);
                            }
                        }
                    }
                }
            }
            Task::Pdf => export_pdf(app, ui, bs, &path),
            Task::Print => print(app, ui, bs, &path),
            Task::Data => data_setting(app, ui),
            Task::Compare => {
                dim(ui, l.t(
                        "Compares the saved file with another one through the model: tables, measures, pages, visuals.",
                        "Compare le fichier enregistré avec un autre à travers le modèle : tables, mesures, pages, visuels.",
                    ));
                dim(ui, l.t(
                        "Open the older version and choose the newer one: + is what the newer one adds, - what it no longer has.",
                        "Ouvrez la version la plus ancienne et choisissez la plus récente : + est ce que la plus récente ajoute, - ce qu'elle n'a plus.",
                    ));
                ui.add_space(8.0);
                let other = if app.shell.pick_file.is_some() {
                    let go = widgets::primary(
                        ui,
                        l.t("Choose a file…", "Choisir un fichier…"),
                        !path.is_empty(),
                        l.t("Save the file first.", "Enregistrez d'abord le fichier."),
                    )
                    .clicked();
                    app.pick_file_at(egui::Id::unique("backstage.compare"), go)
                        .map(|p| p.display().to_string())
                } else {
                    target(app, bs, ui, "", &[])
                };
                if let Some(b) = other
                    && !path.is_empty()
                {
                    app.run(actions::file_diff(&path, &b), Then::Output(Task::Compare.id()));
                }
            }
        }
        ui.add_space(14.0);
        output(app, ui, bs.task);
    });
    let Some(i) = picked else { return };
    if let Some(task) = Task::ALL.get(i) {
        if bs.task != *task {
            bs.task = *task;
            bs.target.clear();
        }
    } else if let Some(c) = i.checked_sub(Task::ALL.len()).and_then(|i| commands.get(i)) {
        let p = crate::ribbon::prefill(app, c, None);
        crate::ribbon::invoke(app, c.id, p);
        app.close_backstage_now = true;
    }
}

/// Redact a copy for sharing (`file.redact`): the saved file written without its queries, comments and
/// descriptions, the connection strings, credentials, servers, databases, paths and URLs found elsewhere
/// (and, on request, its stored text values) replaced by placeholders; the open file is not touched.
fn redact(app: &mut App, ui: &mut Ui, bs: &mut Backstage, path: &str, dirty: bool) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    dim(ui, l.t(
        "Writes a copy of the saved file for a bug report, without the text of its queries, its comments, its descriptions and the settings of its sources; addresses, accounts and credentials found elsewhere become placeholders. The names, the stored rows and the texts of the report stay: the copy is read again, and everything that nobody checked is listed. Read that list before you share it; the open file is not touched.",
        "Écrit une copie du fichier enregistré pour un rapport de bogue, sans le texte de ses requêtes, ses commentaires, ses descriptions ni les paramètres de ses sources ; les adresses, comptes et informations d'identification trouvés ailleurs deviennent des valeurs de remplacement. Les noms, les lignes stockées et les textes du rapport restent : la copie est relue, et tout ce que personne n'a vérifié est indiqué. Lisez cette liste avant de la partager ; le fichier ouvert n'est pas modifié.",
    ));
    if dirty {
        ui.label(
            RichText::new(l.t(
                "⚠ Unsaved edits are not in the saved file: save first.",
                "⚠ Les modifications non enregistrées ne sont pas dans le fichier : enregistrez d'abord.",
            ))
            .color(t.warn),
        );
    }
    ui.add_space(8.0);
    let before = bs.redact;
    ui.checkbox(
        &mut bs.redact.data,
        l.t(
            "Replace the stored text values too (numbers and dates are kept)",
            "Remplacer aussi les valeurs texte stockées (les nombres et les dates sont conservés)",
        ),
    );
    ui.checkbox(
        &mut bs.redact.texts,
        l.t(
            "Replace the texts that the report shows by plain ones of their length (names and filters are kept)",
            "Remplacer les textes que le rapport affiche par des textes neutres de même longueur (les noms et les filtres sont conservés)",
        ),
    );
    ui.checkbox(
        &mut bs.redact.pictures,
        l.t(
            "Replace the pictures of the report by plain ones of their size",
            "Remplacer les images du rapport par des images unies de même taille",
        ),
    );
    // the list shown is the other choice's
    if bs.redact != before
        && app
            .output
            .as_ref()
            .is_some_and(|(id, _)| *id == Task::Redact.id())
    {
        app.output = None;
    }
    ui.add_space(6.0);
    let ext = path
        .rsplit_once('.')
        .map_or("pbip", |(_, e)| e)
        .to_ascii_lowercase();
    let ext = if ["pbix", "pbit", "pbip"].contains(&ext.as_str()) {
        ext
    } else {
        "pbip".into()
    };
    if path.is_empty() {
        dim(ui, l.t("Save the file first.", "Enregistrez d'abord le fichier."));
        return;
    }
    // (a reader of a server runs no command: the list comes with the copy downloaded)
    if !app.shell.no_commands && !app.reads_only() {
        let preview = ui
            .button(l.t("Show what would be replaced", "Afficher ce qui serait remplacé"))
            .on_hover_text(l.t(
                "Lists the values by kind and place, without showing them; writes nothing",
                "Liste les valeurs par type et par emplacement, sans les afficher ; n'écrit rien",
            ));
        if preview.clicked() {
            app.run(
                actions::file_redact_preview(path, bs.redact),
                Then::Output(Task::Redact.id()),
            );
        }
        ui.add_space(6.0);
    }
    if app.shell.view_exports {
        // the browser on a server: the server redacts the saved file, the browser downloads it
        if download_button(
            app,
            ui,
            l.t(
                "Redacts a copy of the saved file and downloads it (a project as a ZIP of its folder)",
                "Anonymise une copie du fichier enregistré et la télécharge (un projet en ZIP de son dossier)",
            ),
        ) {
            let action = actions::view_export_redact(bs.redact);
            app.export_view("file.redact", action, Task::Redact.id());
        }
    } else if let Some(to) = target(
        app,
        bs,
        ui,
        &default_name(path, &ext, " (redacted)"),
        &[ext.as_str()],
    ) {
        let then = exported(app, Task::Redact, &to);
        app.run(actions::file_redact(path, &to, bs.redact), then);
    }
}

/// The formats of Document the model: (id, extension, English label, French label); `folder`
/// is Markdown written as a folder (`model.document {split}`), on the desktop only.
pub const DOC_FORMATS: [(&str, &str, &str, &str); 4] = [
    (
        "html",
        "html",
        "Web page: one file with contents and search",
        "Page web : un fichier avec sommaire et recherche",
    ),
    ("markdown", "md", "Markdown: one file", "Markdown : un fichier"),
    (
        "folder",
        "md",
        "Markdown: a folder with a file per table",
        "Markdown : un dossier avec un fichier par table",
    ),
    (
        "xlsx",
        "xlsx",
        "Excel workbook: a sheet per kind of object",
        "Classeur Excel : une feuille par type d'objet",
    ),
];

/// Document the model (`model.document`): a data dictionary of the open model (tables, columns,
/// measures, relationships, hierarchies, roles, calculation groups, perspectives, translations,
/// queries) with where each object is used, as a web page, Markdown or an Excel workbook.
fn document(app: &mut App, ui: &mut Ui, bs: &mut Backstage, path: &str) {
    let l = app.lang;
    dim(ui, l.t(
        "Writes a data dictionary of the open model, unsaved edits included: tables, columns, measures, relationships, hierarchies, roles, calculation groups, perspectives, translations and queries, with where each one is used in the report and the model.",
        "Écrit un dictionnaire de données du modèle ouvert, modifications non enregistrées comprises : tables, colonnes, mesures, relations, hiérarchies, rôles, groupes de calcul, perspectives, traductions et requêtes, avec l'endroit où chacun est utilisé dans le rapport et le modèle.",
    ));
    ui.add_space(8.0);
    // a folder cannot be downloaded: the browser writes one file
    let folders = app.shell.download.is_none() && !app.shell.view_exports;
    if !folders && bs.doc_format == "folder" {
        bs.doc_format = "markdown";
    }
    ui.label(RichText::new(l.t("Format", "Format")).strong());
    for (id, _, en, fr) in DOC_FORMATS {
        if id == "folder" && !folders {
            continue;
        }
        if ui.radio_value(&mut bs.doc_format, id, l.t(en, fr)).changed() {
            bs.target.clear();
        }
    }
    ui.add_space(6.0);
    ui.checkbox(
        &mut bs.doc_usage,
        l.t(
            "Say where each object is used (visuals, filters, bookmarks, row filters, other DAX)",
            "Indiquer où chaque objet est utilisé (visuels, filtres, signets, filtres de lignes, autre DAX)",
        ),
    );
    if bs.doc_usage {
        document_reports(app, ui, bs);
    }
    ui.checkbox(
        &mut bs.doc_hidden,
        l.t("Include hidden objects", "Inclure les objets masqués"),
    );
    ui.add_space(6.0);
    ui.label(RichText::new(l.t("Power Query text", "Texte Power Query")).strong());
    ui.radio_value(&mut bs.doc_m, "full", l.t("As it is", "Tel quel"));
    ui.radio_value(
        &mut bs.doc_m,
        "redact",
        l.t(
            "Its shape alone: functions and the model's names, every other text, number and name replaced",
            "Sa forme seule : les fonctions et les noms du modèle, tout autre texte, nombre ou nom étant remplacé",
        ),
    );
    ui.radio_value(&mut bs.doc_m, "omit", l.t("Left out", "Omis"));
    ui.add_space(8.0);
    if app.shell.view_exports {
        // the browser on a server: the server documents the model it serves, the browser downloads it
        if download_button(
            app,
            ui,
            l.t(
                "Documents the model and downloads the file",
                "Documente le modèle et télécharge le fichier",
            ),
        ) {
            let action = actions::view_export_document(bs.doc_format, bs.doc_usage, bs.doc_hidden, bs.doc_m);
            app.export_view("model.document", action, Task::Document.id());
        }
        return;
    }
    let ext = DOC_FORMATS
        .iter()
        .find(|f| f.0 == bs.doc_format)
        .map_or("html", |f| f.1);
    if let Some(to) = target(app, bs, ui, &default_name(path, ext, " (documentation)"), &[ext]) {
        let split = bs.doc_format == "folder";
        // a folder is named after the file picked, without its extension
        let to = if split {
            to.strip_suffix(".md").unwrap_or(&to).to_string()
        } else {
            to
        };
        let format = if split { "markdown" } else { bs.doc_format };
        let then = if split {
            Then::Output(Task::Document.id())
        } else {
            exported(app, Task::Document, &to)
        };
        app.run(
            actions::model_document(
                &to,
                format,
                split,
                bs.doc_usage,
                bs.doc_hidden,
                bs.doc_m,
                &bs.doc_reports,
            ),
            then,
        );
    }
}

/// The other reports bound to the model whose usage Document the model lists too: each with a
/// Remove button, and a button to add one (where the shell picks files).
fn document_reports(app: &App, ui: &mut Ui, bs: &mut Backstage) {
    if app.shell.pick_file.is_none() || app.shell.view_exports {
        return;
    }
    let l = app.lang;
    ui.indent("bicraft-doc-reports", |ui| {
        let mut gone = None;
        for (i, r) in bs.doc_reports.iter().enumerate() {
            let name = r.rsplit(['/', '\\']).next().unwrap_or(r);
            ui.horizontal(|ui| {
                ui.label(name).on_hover_text(r);
                let b = ui.small_button(l.t("Remove", "Retirer"));
                let words = crate::tr!(l, "Remove {name}", "Retirer {name}", name);
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &words));
                if b.clicked() {
                    gone = Some(i);
                }
            });
        }
        if let Some(i) = gone {
            bs.doc_reports.remove(i);
        }
        let go = ui
            .button(l.t("Add another report…", "Ajouter un autre rapport…"))
            .on_hover_text(l.t(
                "Also say where that report uses the model's objects",
                "Indiquer aussi où ce rapport utilise les objets du modèle",
            ))
            .clicked();
        if let Some(p) = app.pick_file_at(egui::Id::unique("backstage.document.reports"), go) {
            let p = p.display().to_string();
            if !bs.doc_reports.contains(&p) {
                bs.doc_reports.push(p);
            }
        }
    });
}

/// The Download button of an export the server makes from the view and the browser downloads
/// (the browser on a server, [`crate::shell::Shell::view_exports`]); true when clicked.
fn download_button(app: &App, ui: &mut Ui, hint: &str) -> bool {
    let l = app.lang;
    widgets::primary(ui, l.t("Download", "Télécharger"), true, hint).clicked()
}

/// How an export's answer is kept: its task's output, then (the browser) the download of the
/// workspace file `to` it wrote.
fn exported(app: &App, task: Task, to: &str) -> Then {
    if app.shell.download.is_some() {
        Then::Download(task.id(), to.to_string())
    } else {
        Then::Output(task.id())
    }
}

/// Export to PDF: every page (hidden ones on request), the page shown, or a range; one PDF page
/// per report page (`report.export_pdf`).
fn export_pdf(app: &mut App, ui: &mut Ui, bs: &mut Backstage, path: &str) {
    let l = app.lang;
    let Some(pages) = pdf_pages(
        app,
        ui,
        bs,
        l.t(
            "Writes the report's pages to one PDF file, a PDF page per report page: shapes and charts as vectors, text you can select and search, with its fonts embedded, a bookmark per page and a structure for screen readers.",
            "Écrit les pages du rapport dans un fichier PDF, une page PDF par page du rapport : formes et graphiques vectoriels, texte sélectionnable et cherchable, polices incorporées, un signet par page et une structure pour les lecteurs d'écran.",
        ),
    ) else {
        return;
    };
    ui.checkbox(
        &mut bs.pdf_archive,
        l.t(
            "Archival PDF (PDF/A-2b): metadata and sRGB colours for long-term keeping",
            "PDF d'archivage (PDF/A-2b) : métadonnées et couleurs sRGB pour la conservation à long terme",
        ),
    );
    // the pages as the app shows them, until the box is changed
    let mut contrast = bs.pdf_contrast.unwrap_or(app.prefs.report_contrast);
    if contrast_box(ui, l, &mut contrast) {
        bs.pdf_contrast = Some(contrast);
    }
    ui.add_space(8.0);
    if app.shell.view_exports {
        // the browser on a server: the server writes the PDF of this view, the browser downloads it
        if widgets::primary(
            ui,
            l.t("Download", "Télécharger"),
            true,
            l.t(
                "Exports the pages as you see them and downloads the PDF",
                "Exporte les pages telles que vous les voyez et télécharge le PDF",
            ),
        )
        .clicked()
        {
            let mut action = actions::view_export_pdf(pages, bs.pdf_hidden, bs.pdf_archive, contrast);
            actions::put_scroll(&mut action, &app.scroll);
            app.export_view("report.export_pdf", action, Task::Pdf.id());
        }
        return;
    }
    let ext = "pdf";
    if let Some(to) = target(app, bs, ui, &default_name(path, ext, ""), &[ext]) {
        let then = exported(app, Task::Pdf, &to);
        let mut c = actions::report_export_pdf(&to, pages, bs.pdf_hidden, bs.pdf_archive, contrast);
        actions::put_scroll(&mut c.params, &app.scroll);
        app.run(c, then);
    }
}

/// The choice of the high-contrast palette for a PDF; whether it was changed.
fn contrast_box(ui: &mut Ui, l: Lang, on: &mut bool) -> bool {
    let words = l.t(
        "High-contrast colours: black pages, white text and bright series colours (the report does not change)",
        "Couleurs à contraste élevé : pages noires, texte blanc et couleurs de série vives (le rapport ne change pas)",
    );
    ui.checkbox(on, words).changed()
}

/// Print: the pages picked as Export to PDF picks them, written to a PDF that the operating
/// system's PDF application opens to print (the desktop), or that the browser prints
/// (`report.print`; on a server, the view's PDF, [`crate::shell::Shell::view_exports`]).
fn print(app: &mut App, ui: &mut Ui, bs: &mut Backstage, path: &str) {
    let l = app.lang;
    let browser = app.shell.print.is_some();
    let what = if app.shell.view_exports {
        l.t(
            "Exports the pages as you see them to a PDF, then opens your browser's print dialog on it (the PDF is downloaded when the browser cannot print it).",
            "Exporte les pages telles que vous les voyez dans un PDF, puis ouvre dessus la boîte de dialogue d'impression de votre navigateur (le PDF est téléchargé quand le navigateur ne peut pas l'imprimer).",
        )
    } else if browser {
        l.t(
            "Writes the pages to a PDF in the workspace, then opens your browser's print dialog on it.",
            "Écrit les pages dans un PDF de l'espace de travail, puis ouvre dessus la boîte de dialogue d'impression de votre navigateur.",
        )
    } else {
        l.t(
            "Writes the pages to a PDF, then opens it in your PDF application, where you print it.",
            "Écrit les pages dans un PDF, puis l'ouvre dans votre application PDF, où vous l'imprimez.",
        )
    };
    let Some(pages) = pdf_pages(app, ui, bs, what) else {
        return;
    };
    // (off until it is asked for, whatever the view shows: black pages take a printer's ink)
    contrast_box(ui, l, &mut bs.print_contrast);
    ui.add_space(8.0);
    if widgets::primary(ui, l.t("Print…", "Imprimer…"), true, "").clicked() {
        if app.shell.view_exports {
            // the server exports this view's PDF; the browser prints it
            let mut action = actions::view_print(pages, bs.pdf_hidden, bs.print_contrast);
            actions::put_scroll(&mut action, &app.scroll);
            app.export_view("report.export_pdf", action, Task::Print.id());
        } else if browser {
            let to = default_name(path, "pdf", "-print");
            let then = Then::Print(Task::Print.id(), to.clone());
            let mut c = actions::report_print(pages, bs.pdf_hidden, bs.print_contrast, Some(&to));
            actions::put_scroll(&mut c.params, &app.scroll);
            app.run(c, then);
        } else {
            let mut c = actions::report_print(pages, bs.pdf_hidden, bs.print_contrast, None);
            actions::put_scroll(&mut c.params, &app.scroll);
            app.run(c, Then::Output(Task::Print.id()));
        }
    }
}

/// The page choice of Export to PDF and Print, under `what` the task does: every page (hidden
/// ones on request), the page shown, or a range, as `report.export_pdf` takes `pages`; `None`
/// while there is nothing to export (no page, a range that is not one).
fn pdf_pages(app: &App, ui: &mut Ui, bs: &mut Backstage, what: &str) -> Option<Value> {
    let l = app.lang;
    let names = app.page_names();
    if names.is_empty() {
        dim(
            ui,
            l.t(
                "This file has no report page.",
                "Ce fichier n'a pas de page de rapport.",
            ),
        );
        return None;
    }
    dim(ui, what);
    ui.add_space(8.0);
    let current = names
        .get(app.active_page())
        .map(|p| p.1.clone())
        .unwrap_or_default();
    ui.radio_value(&mut bs.pdf_pages, "all", l.t("All pages", "Toutes les pages"));
    ui.radio_value(
        &mut bs.pdf_pages,
        "current",
        crate::tr!(
            l,
            "Current page only: “{current}”",
            "Page actuelle seulement : “{current}”",
            current = clip(&current, 60)
        ),
    );
    ui.horizontal(|ui| {
        ui.radio_value(&mut bs.pdf_pages, "range", l.t("Pages:", "Pages :"));
        let r = ui
            .add(
                crate::text_box::TextEdit::singleline(&mut bs.pdf_range)
                    .char_limit(60)
                    .desired_width(120.0)
                    .hint_text("1-3, 5"),
            )
            .accessible_name(l.t("Pages to export", "Pages à exporter"));
        if r.changed() {
            bs.pdf_pages = "range";
        }
        dim(
            ui,
            &crate::tr!(l, "of {count}", "sur {count}", count = names.len()),
        );
    });
    let hidden = names.iter().filter(|p| p.2).count();
    if hidden > 0 {
        ui.checkbox(
            &mut bs.pdf_hidden,
            crate::tr!(
                l,
                "Include hidden pages ({hidden})",
                "Inclure les pages masquées ({hidden})",
                hidden
            ),
        );
    }
    ui.add_space(8.0);
    let range = bs.pdf_range.trim().to_string();
    let range_ok = !range.is_empty()
        && range
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '-' | ',' | ' '));
    if bs.pdf_pages == "range" && !range_ok {
        dim(
            ui,
            l.t(
                "Type page numbers, as 1-3, 5.",
                "Tapez des numéros de page, comme 1-3, 5.",
            ),
        );
        return None;
    }
    Some(match bs.pdf_pages {
        "current" => names
            .get(app.active_page())
            .map_or(Value::from("current"), |p| Value::from(p.0.clone())),
        // a single number is a 1-based page, as a print dialog takes it
        "range" if !range.contains(['-', ',']) => Value::from(format!("{range}-{range}")),
        "range" => Value::from(range),
        _ => Value::from("all"),
    })
}

/// The report's Export data setting (`report.settings {export_data}`): what a visual's Export data
/// may write.
fn data_setting(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    dim(ui, l.t(
        "A visual's data is exported from its More options (⋯) menu or right-click: Export data. This setting of the report says what may be exported.",
        "Les données d'un visuel s'exportent depuis son menu Plus d'options (⋯) ou le clic droit : Exporter les données. Ce paramètre du rapport dit ce qui peut l'être.",
    ));
    ui.add_space(8.0);
    let mode = crate::export_dialog::mode(app);
    let can = crate::ribbon::state(app, "report.settings");
    let mut pick: Option<&str> = None;
    for (id, en, fr) in [
        (
            "AllowSummarized",
            "Allow summarized data only",
            "Autoriser les données résumées seulement",
        ),
        (
            "AllowSummarizedAndUnderlying",
            "Allow summarized and underlying data",
            "Autoriser les données résumées et sous-jacentes",
        ),
        (
            "None",
            "Don't allow exporting data",
            "Ne pas autoriser l'export des données",
        ),
    ] {
        let r = ui.add_enabled(can.is_ok(), egui::RadioButton::new(mode == id, l.t(en, fr)));
        let r = crate::panes::reason(r, l, &can);
        if r.clicked() && mode != id {
            pick = Some(id);
        }
    }
    if let Err(why) = &can {
        dim(
            ui,
            &crate::tr!(l, "Unavailable: {why}", "Indisponible : {why}", why),
        );
    }
    if let Some(m) = pick {
        app.run(actions::report_export_setting(m), Then::Output(Task::Data.id()));
    }
}

/// What a view's export gave (the browser on a server), in words: the file downloaded, or handed to the
/// browser's print dialog; `None` when `v` names no file.
pub(crate) fn view_exported(l: Lang, v: &Value) -> Option<String> {
    let n = clip(v.get("download").and(v.get("name"))?.as_str()?, 300);
    Some(if v.get("printed").and_then(Value::as_bool) == Some(true) {
        crate::tr!(
            l,
            "✓ Sent to your browser's print dialog: {n}",
            "✓ Envoyé à la boîte de dialogue d'impression de votre navigateur : {n}",
            n
        )
    } else {
        crate::tr!(l, "✓ Downloaded: {n}", "✓ Téléchargé : {n}", n)
    })
}

/// The last output of an Export task: what was written, the warnings, the diff's text.
fn output(app: &App, ui: &mut Ui, task: Task) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let Some((id, r)) = &app.output else { return };
    if *id != task.id() {
        return;
    }
    widgets::card(&t).show(ui, |ui| {
        ui.set_width(ui.available_width());
        match r {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(l.t("Running…", "Exécution…"));
                });
            }
            Some(Err(e)) => {
                ui.label(RichText::new(format!("✕ {}", crate::export_dialog::reason(l, e))).color(t.err));
            }
            Some(Ok(v)) => {
                let written = ["path", "to", "out"]
                    .iter()
                    .find_map(|k| v.get(*k).and_then(Value::as_str))
                    .map(str::to_string)
                    .or_else(|| {
                        v.get("pages")
                            .and_then(Value::as_array)
                            .and_then(|a| a.first())
                            .and_then(|p| p.get("out").or_else(|| p.get("path")))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    })
                    // Save As: the file now open
                    .or_else(|| match (task, &app.origin) {
                        (Task::SaveAs, Some(_)) => app
                            .loaded
                            .as_ref()
                            .and_then(|x| x.snap.pointer("/source/path"))
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        _ => None,
                    });
                if let Some(text) = v.get("text").and_then(Value::as_str) {
                    let identical = v.get("identical").and_then(Value::as_bool) == Some(true);
                    ui.label(
                        RichText::new(if identical {
                            l.t(
                                "✓ The two files are the same.",
                                "✓ Les deux fichiers sont identiques.",
                            )
                        } else {
                            l.t("Differences:", "Différences :")
                        })
                        .color(if identical { t.ok } else { t.text }),
                    );
                    egui::ScrollArea::vertical()
                        .id_salt("bicraft-diff")
                        .max_height(360.0)
                        .show(ui, |ui| {
                            for line in text.lines().take(2000) {
                                ui.label(RichText::new(clip(line, 300)).monospace());
                            }
                        });
                } else if v.get("dry_run").and_then(Value::as_bool) == Some(true) {
                    let text = redacted_text(v, l);
                    let r = ui.label(RichText::new(&text).color(t.text));
                    crate::keyboard::live_region(ui.ctx(), r.id, &text);
                    redacted_left_out(ui, v, l);
                    redacted_unchecked(ui, v, l);
                    redacted_places(ui, v, l);
                } else {
                    // a view's export (the browser on a server) names the file downloaded
                    let exported = view_exported(l, v);
                    ui.label(
                        RichText::new(match (exported, &written) {
                            (Some(said), _) => said,
                            (None, Some(p)) => {
                                crate::tr!(l, "✓ Written: {p}", "✓ Écrit : {p}", p = clip(p, 300))
                            }
                            (None, None) => l.t("✓ Done.", "✓ Terminé.").to_string(),
                        })
                        .color(t.ok),
                    );
                    if v.get("opened").and_then(Value::as_bool) == Some(true) {
                        ui.label(l.t(
                            "Opened in your PDF application: print it from there.",
                            "Ouvert dans votre application PDF : imprimez-le depuis celle-ci.",
                        ));
                    }
                    // Document the model: what the document holds
                    if let Some(c) = v.get("counts").filter(|c| c.get("measures").is_some()) {
                        let n = |k: &str| c.get(k).and_then(Value::as_u64).unwrap_or(0);
                        ui.label(
                            [
                                crate::trn!(
                                    l,
                                    n("tables"),
                                    ["{n} table", "{n} tables"],
                                    ["{n} table", "{n} tables"]
                                ),
                                crate::trn!(
                                    l,
                                    n("columns"),
                                    ["{n} column", "{n} columns"],
                                    ["{n} colonne", "{n} colonnes"]
                                ),
                                crate::trn!(
                                    l,
                                    n("measures"),
                                    ["{n} measure", "{n} measures"],
                                    ["{n} mesure", "{n} mesures"]
                                ),
                                crate::trn!(
                                    l,
                                    n("relationships"),
                                    ["{n} relationship", "{n} relationships"],
                                    ["{n} relation", "{n} relations"]
                                ),
                            ]
                            .join(" · "),
                        );
                    }
                    // Redact a copy: what was replaced, and the check of the written bytes
                    if v.get("redacted").is_some() {
                        ui.label(redacted_text(v, l));
                        redacted_left_out(ui, v, l);
                        redacted_unchecked(ui, v, l);
                        for n in v
                            .get("notes")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .take(20)
                        {
                            if let Some(s) = n.as_str() {
                                dim(ui, &clip(s, 300));
                            }
                        }
                        redacted_places(ui, v, l);
                    }
                }
                for w in v
                    .get("warnings")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .take(50)
                {
                    let s = w.as_str().map_or_else(|| w.to_string(), str::to_string);
                    ui.label(RichText::new(format!("⚠ {}", clip(&s, 300))).color(t.warn));
                }
            }
        }
    });
}

/// Redact a copy, in one line: how many values it replaced, or would (`dry_run`).
fn redacted_text(v: &Value, l: Lang) -> String {
    let n = v.get("redacted").and_then(Value::as_u64).unwrap_or(0);
    let data = v.get("data_values").and_then(Value::as_u64).unwrap_or(0);
    let dry = v.get("dry_run").and_then(Value::as_bool) == Some(true);
    let values = if dry {
        crate::trn!(
            l,
            n,
            ["{n} value would be replaced", "{n} values would be replaced"],
            ["{n} valeur serait remplacée", "{n} valeurs seraient remplacées"]
        )
    } else {
        crate::trn!(
            l,
            n,
            ["{n} value replaced", "{n} values replaced"],
            ["{n} valeur remplacée", "{n} valeurs remplacées"]
        )
    };
    let data = crate::trn!(
        l,
        data,
        ["{n} data value", "{n} data values"],
        ["{n} valeur de données", "{n} valeurs de données"]
    );
    let end = if dry {
        l.t("nothing was written", "rien n'a été écrit")
    } else {
        l.t(
            "nothing proves that a copy holds no secret: read what is listed before you share it",
            "rien ne prouve qu'une copie ne contient aucun secret : lisez ce qui est indiqué avant de la partager",
        )
    };
    format!("{values} · {data} · {end}")
}

/// What `file.redact` left out of the copy, whatever it said: (code, English, French).
const REDACT_LEFT_OUT: [(&str, &str, &str); 10] = [
    (
        "queries",
        "The text of the queries and parameters: each gives the same columns and types, and does not refresh",
        "Le texte des requêtes et des paramètres : chacun donne les mêmes colonnes et types, et ne s'actualise pas",
    ),
    (
        "comments",
        "The comments of the formulas",
        "Les commentaires des formules",
    ),
    ("descriptions", "The descriptions", "Les descriptions"),
    (
        "annotations",
        "The annotations and extended properties that Power BI does not write itself",
        "Les annotations et propriétés étendues que Power BI n'écrit pas lui-même",
    ),
    (
        "source_settings",
        "The settings of the data sources",
        "Les paramètres des sources de données",
    ),
    (
        "synonyms",
        "The synonyms and terms of Q&A",
        "Les synonymes et termes de Q&R",
    ),
    (
        "tags",
        "The lineage tags that are no identifier",
        "Les étiquettes de lignage qui ne sont pas un identifiant",
    ),
    (
        "pictures",
        "The pictures of the report: each is a plain one of its size",
        "Les images du rapport : chacune est une image unie de même taille",
    ),
    (
        "texts",
        "The texts that the report shows: each is a plain one of its length",
        "Les textes que le rapport affiche : chacun est un texte neutre de même longueur",
    ),
    (
        "parts",
        "The parts and files that a copy does not need",
        "Les parties et fichiers dont une copie n'a pas besoin",
    ),
];

/// What `file.redact` kept because it is known to be harmless, or because the file needs it.
const REDACT_KEPT: [(&str, &str, &str); 2] = [
    (
        "names",
        "Names are kept as they are, those that formulas give to variables and columns too: read them",
        "Les noms sont conservés tels quels, y compris ceux que les formules donnent aux variables et aux colonnes : lisez-les",
    ),
    (
        "words",
        "The words of the file formats, colours, number formats, identifiers, numbers of four digits at most and texts of two characters are kept and not listed",
        "Les mots des formats de fichier, les couleurs, les formats de nombre, les identifiants, les nombres de quatre chiffres au plus et les textes de deux caractères sont conservés et ne sont pas indiqués",
    ),
];

/// What the copy keeps that nobody checked: (code, English, French).
const REDACT_DOUBTS: [(&str, &str, &str); 22] = [
    (
        "rows",
        "The stored rows are kept: replace the stored text values too to take out their texts",
        "Les lignes stockées sont conservées : remplacez aussi les valeurs texte stockées pour en retirer les textes",
    ),
    (
        "numbers",
        "The numbers, dates and logical values of the rows are kept",
        "Les nombres, dates et valeurs logiques des lignes sont conservés",
    ),
    (
        "formula_text",
        "A formula holds a text or a number that is no name of the model",
        "Une formule contient un texte ou un nombre qui n'est pas un nom du modèle",
    ),
    (
        "format_text",
        "A number format holds a text",
        "Un format de nombre contient un texte",
    ),
    (
        "report_text",
        "A text of the report: a text box, a title, a filter, a setting",
        "Un texte du rapport : une zone de texte, un titre, un filtre, un paramètre",
    ),
    ("file_text", "The text of a file", "Le texte d'un fichier"),
    (
        "picture",
        "A picture, which may show anything",
        "Une image, qui peut montrer n'importe quoi",
    ),
    ("font", "A font", "Une police"),
    (
        "visual_code",
        "The code and the files of a custom visual",
        "Le code et les fichiers d'un visuel personnalisé",
    ),
    (
        "property",
        "A property that BIcraft does not know",
        "Une propriété que BIcraft ne connaît pas",
    ),
    (
        "query_kept",
        "A query that is not the small one that takes its place",
        "Une requête qui n'est pas la petite requête qui la remplace",
    ),
    (
        "too_deep",
        "A text nested too deep to be read",
        "Un texte trop imbriqué pour être lu",
    ),
    (
        "part_unknown",
        "A part BIcraft does not know was copied as it is",
        "Une partie que BIcraft ne connaît pas a été copiée telle quelle",
    ),
    (
        "part_unread",
        "A part does not read as what its name says",
        "Une partie n'est pas lisible comme son nom l'indique",
    ),
    (
        "in_a_name",
        "An address, an account or a credential is also part of a name, and names are kept",
        "Une adresse, un compte ou une information d'identification fait aussi partie d'un nom, et les noms sont conservés",
    ),
    (
        "picture_text",
        "A picture keeps an account or a credential in the texts beside its image, and pictures are kept",
        "Une image garde un compte ou une information d'identification dans les textes joints à l'image, et les images sont conservées",
    ),
    (
        "data_kept",
        "The text values of a table could not be replaced",
        "Les valeurs texte d'une table n'ont pas pu être remplacées",
    ),
    (
        "data_unread",
        "The stored data could not be searched",
        "Les données stockées n'ont pas pu être examinées",
    ),
    (
        "old_rows",
        "The stored data may keep values that no row has any more",
        "Les données stockées gardent peut-être des valeurs qu'aucune ligne n'a plus",
    ),
    (
        "old_files",
        "The stored data holds a file that belongs to no table of the model",
        "Les données stockées contiennent un fichier qui n'appartient à aucune table du modèle",
    ),
    (
        "backup_text",
        "A document of the stored data holds a text that BIcraft does not know",
        "Un document des données stockées contient un texte que BIcraft ne connaît pas",
    ),
    (
        "metadata_record",
        "A record of the model's metadata that BIcraft does not know",
        "Un enregistrement des métadonnées du modèle que BIcraft ne connaît pas",
    ),
];

/// The words of what an item of Redact a copy's answer says.
fn redacted_words<'a>(all: &'a [(&str, &'a str, &'a str)], item: &'a Value, l: Lang) -> &'a str {
    let text = |k: &str| item.get(k).and_then(Value::as_str).unwrap_or_default();
    let known = all.iter().find(|(c, _, _)| *c == text("code"));
    known.map_or_else(|| text("what"), |(_, en, fr)| l.t(en, fr))
}

/// What Redact a copy left out, with how many of each.
fn redacted_left_out(ui: &mut Ui, v: &Value, l: Lang) {
    let all = v.get("left_out").and_then(Value::as_array);
    let all = all.map_or(&[][..], Vec::as_slice);
    if all.is_empty() {
        return;
    }
    ui.label(RichText::new(l.t("Not in the copy:", "Absent de la copie :")).strong());
    for x in all {
        let n = x.get("count").and_then(Value::as_u64).unwrap_or(0);
        dim(
            ui,
            &format!("    {} ({n})", redacted_words(&REDACT_LEFT_OUT, x, l)),
        );
    }
}

/// What Redact a copy kept, unchecked first: what each thing is, then its places.
fn redacted_unchecked(ui: &mut Ui, v: &Value, l: Lang) {
    let t = Tokens::get(ui.ctx());
    let list = |k: &str| {
        let all = v.get("check").and_then(|c| c.get(k)).and_then(Value::as_array);
        all.map_or(&[][..], Vec::as_slice)
    };
    const SHOWN: usize = 500;
    let height = (ui.ctx().content_rect().height() * 0.45).max(160.0);
    for (key, title, words, warn) in [
        (
            "unchecked",
            l.t(
                "In the copy, checked by nobody:",
                "Dans la copie, vérifié par personne :",
            ),
            &REDACT_DOUBTS[..],
            true,
        ),
        (
            "kept",
            l.t("Kept on purpose:", "Conservé volontairement :"),
            &REDACT_KEPT[..],
            false,
        ),
    ] {
        let all = list(key);
        if all.is_empty() {
            continue;
        }
        ui.label(RichText::new(title).strong());
        let mut kinds: Vec<(&str, Vec<&str>)> = Vec::new();
        for x in all {
            let place = x.get("place").and_then(Value::as_str).unwrap_or_default();
            let what = redacted_words(words, x, l);
            match kinds.iter_mut().find(|(w, _)| *w == what) {
                Some((_, places)) => places.push(place),
                None => kinds.push((what, vec![place])),
            }
        }
        egui::ScrollArea::vertical()
            .id_salt(("bicraft-redact-list", key))
            .max_height(height)
            .show(ui, |ui| {
                for (what, places) in kinds {
                    let line = if warn {
                        format!("⚠ {what} ({})", places.len())
                    } else {
                        format!("{what} ({})", places.len())
                    };
                    ui.label(RichText::new(line).color(if warn { t.warn } else { t.text }));
                    for p in places.iter().take(SHOWN) {
                        dim(ui, &format!("    {}", clip(p, 200)));
                    }
                    let more = u64::try_from(places.len().saturating_sub(SHOWN)).unwrap_or(0);
                    if more > 0 {
                        dim(
                            ui,
                            &crate::trn!(
                                l,
                                more,
                                ["and {n} other place", "and {n} other places"],
                                ["et {n} autre emplacement", "et {n} autres emplacements"]
                            ),
                        );
                    }
                }
            });
    }
}

/// The kinds of values `file.redact` replaces, in the order listed: (id, English, French).
const REDACTED_KINDS: [(&str, &str, &str); 10] = [
    ("connection", "Connection strings", "Chaînes de connexion"),
    ("credential", "Credentials", "Informations d'identification"),
    ("account", "Accounts", "Comptes"),
    ("server", "Servers", "Serveurs"),
    ("database", "Databases", "Bases de données"),
    ("schema", "Schemas", "Schémas"),
    ("item", "Source tables", "Tables des sources"),
    ("path", "File paths", "Chemins de fichiers"),
    ("url", "Web addresses", "Adresses web"),
    ("text", "Other texts", "Autres textes"),
];

/// Where Redact a copy replaces values: per kind, each placeholder with its places. The answer
/// holds no original value.
fn redacted_places(ui: &mut Ui, v: &Value, l: Lang) {
    let t = Tokens::get(ui.ctx());
    let all = v
        .get("placeholders")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let kind_of = |p: &Value| {
        let k = p.get("kind").and_then(Value::as_str).unwrap_or_default();
        REDACTED_KINDS.iter().position(|x| x.0 == k)
    };
    let last = REDACTED_KINDS.len().saturating_sub(1);
    let height = (ui.ctx().content_rect().height() * 0.45).max(160.0);
    egui::ScrollArea::vertical()
        .id_salt("bicraft-redacted")
        .max_height(height)
        .show(ui, |ui| {
            for (i, (id, en, fr)) in REDACTED_KINDS.iter().enumerate() {
                // (a kind not known here goes with the other texts)
                let of: Vec<&Value> = all.iter().filter(|p| kind_of(p).unwrap_or(last) == i).collect();
                if of.is_empty() {
                    continue;
                }
                let title = format!("{} ({})", l.t(en, fr), of.len());
                egui::CollapsingHeader::new(title)
                    .id_salt(("bicraft-redacted", id))
                    .default_open(true)
                    .show(ui, |ui| {
                        for p in of.iter().take(500) {
                            let name = p.get("placeholder").and_then(Value::as_str).unwrap_or_default();
                            let count = p.get("count").and_then(Value::as_u64).unwrap_or(0);
                            let times =
                                crate::trn!(l, count, ["{n} time", "{n} times"], ["{n} fois", "{n} fois"]);
                            ui.label(RichText::new(format!("{} · {times}", clip(name, 120))).color(t.text));
                            for at in p.get("places").and_then(Value::as_array).into_iter().flatten() {
                                dim(ui, &format!("    {}", clip(at.as_str().unwrap_or_default(), 300)));
                            }
                        }
                    });
            }
        });
}

/// New project: the name, then (desktop) the folder dialog; the project opens in a new tab.
fn new_dialog(app: &mut App, ctx: &egui::Context, bs: &mut Backstage) {
    let l = app.lang;
    let focus = std::mem::take(&mut bs.new_name_focus);
    let Some(name) = &mut bs.new_name else { return };
    let mut go = false;
    let mut cancel = crate::keyboard::escape(ctx);
    let title = if bs.template.is_some() {
        l.t(
            "New project from a template",
            "Nouveau projet à partir d'un modèle",
        )
    } else {
        l.t("New report", "Nouveau rapport")
    };
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, vec2(0.0, -40.0))
        .show(ctx, |ui| {
            ui.set_min_width(340.0);
            ui.horizontal(|ui| {
                let label = ui.allocate_ui_with_layout(
                    vec2(120.0, 22.0),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(120.0);
                        ui.label(l.t("Project name", "Nom du projet")).id
                    },
                );
                if focus {
                    crate::text_box::focus_next(ui.ctx());
                }
                ui.add(
                    crate::text_box::TextEdit::singleline(name)
                        .char_limit(100)
                        .desired_width(220.0),
                )
                .labelled_by(label.inner);
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(if app.shell.pick_folder.is_some() {
                    l.t(
                        "It is saved as a project (.pbip) in the folder you choose next. File › Save As makes a .pbix of it.",
                        "Il est enregistré en projet (.pbip) dans le dossier choisi ensuite. Fichier › Enregistrer sous en fait un .pbix.",
                    )
                } else {
                    l.t(
                        "Created at the root of the workspace.",
                        "Créé à la racine de l'espace de travail.",
                    )
                })
                .small(),
            );
            let ok = valid_project_name(name);
            let primary = widgets::Primary {
                label: l.t("Create", "Créer"),
                enabled: ok,
                why: l.t(
                    "A name without / \\ : * ? \" < > |",
                    "Un nom sans / \\ : * ? \" < > |",
                ),
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |_| {});
            go = footer.ok() || (ok && ui.input(|i| i.key_pressed(Key::Enter)));
            cancel |= footer.cancel.clicked();
        });
    if go {
        let name = name.trim().to_string();
        let template = bs.template.take();
        bs.new_name = None;
        if app.new_project(&name, template) {
            app.close_backstage_now = true;
        }
    } else if cancel {
        bs.new_name = None;
        bs.template = None;
    }
}

/// A project name Desktop can use as a folder name.
pub fn valid_project_name(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && s.chars().count() <= 100
        && !s.chars().any(bicraft_env::names::refused)
        && !s.ends_with('.')
        && !bicraft_env::files::is_device_name(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_formats_dates_and_names() {
        assert_eq!(
            split_path(r"C:\x\Sales.pbix"),
            ("Sales.pbix".into(), r"C:\x".into())
        );
        assert_eq!(split_path("a/b/Shop.pbip"), ("Shop.pbip".into(), "a/b".into()));
        assert_eq!(split_path("Shop.pbip"), ("Shop.pbip".into(), String::new()));
        assert_eq!(split_path("a/"), ("a/".into(), String::new()));
        assert_eq!(split_path(""), (String::new(), String::new()));
        assert_eq!(format_of("x.PBIX"), "PBIX");
        assert_eq!(format_of("Sales.bim"), "BIM");
        assert_eq!(format_of("noext"), "");
        assert_eq!(fmt_date(0), "—");
        assert_eq!(fmt_date(1_762_214_400), "2025-11-04");
        assert_eq!(fmt_date(951_782_400), "2000-02-29");
        // year boundaries, a leap day's last second, a century that is not leap (G37)
        assert_eq!(fmt_date(946_684_799), "1999-12-31");
        assert_eq!(fmt_date(946_684_800), "2000-01-01");
        assert_eq!(fmt_date(1_709_251_199), "2024-02-29");
        assert_eq!(fmt_date(4_107_542_399), "2100-02-28");
        assert_eq!(fmt_date(4_107_542_400), "2100-03-01");
        assert!(!fmt_date(u64::MAX).is_empty());
        assert_eq!(fmt_bytes(10, Lang::En), "10 bytes");
        assert_eq!(fmt_bytes(1536, Lang::En), "1.5 KB");
        assert_eq!(fmt_bytes(1536, Lang::Fr), "1,5 Ko");
        assert_eq!(fmt_bytes(1536, Lang::from_tag("de")), "1,5 KB");
        assert!(fmt_bytes(u64::MAX, Lang::En).ends_with("TB"));
        assert!(valid_project_name("Sales 2026"));
        for bad in ["", " ", "a/b", "a:b", "..", "a\u{7}b", "x.", "aux.x"] {
            assert!(!valid_project_name(bad), "{bad:?}");
        }
        assert_eq!(default_name("C:/x/Sales.pbix", "pbip", ""), "Sales.pbip");
        assert_eq!(default_name("", "png", ""), concat!("report", ".png"));
        let recent = vec![
            Recent {
                path: "a/Sales.pbix".into(),
                ..Recent::default()
            },
            Recent {
                path: "b/Shop.pbip".into(),
                ..Recent::default()
            },
        ];
        assert_eq!(matching(&recent, "shop").len(), 1);
        assert_eq!(matching(&recent, " ").len(), 2);
        assert_eq!(matching(&recent, "nope").len(), 0);
        assert_eq!(entries(false, false).last(), Some(&Nav::Page(Page::Options)));
        assert_eq!(entries(false, true).last(), Some(&Nav::Quit));
        assert!(entries(true, true).contains(&Nav::Close));
    }
}
