//! The window's reading views (docs/dev/embedding.md, gap G162): the viewer a server's readers get,
//! and the report-only view an embedding page asks for. Pure view state of the window, never
//! written to the file and never an engine command.
//! Role: render ui report (ui)
//!
//! - **Full**: the whole app (an editor's default).
//! - **Viewer**: the title row, a reader's toolbar (Filters and Bookmarks panes, View as, Export
//!   to PDF, Print, and for an editor the way back to editing), the report with its page tabs and
//!   the status bar. No ribbon, view rail, formula bar or editing pane; every command that changes
//!   the report is refused as it is for a reader ([`App::reads_only`]). A server's reader (and
//!   every caller of a `--read-only` server) starts in it and cannot leave it.
//! - **Report**: the report page alone, filling the window, with page tabs or not; nothing else
//!   but the server's model-roles banner. The browser takes it from the app URL (`embed=1`,
//!   `tabs=0|1`, `page=…`: [`from_query`]) and keeps it; on the desktop it is a View toggle, left
//!   with Esc or the corner button.
//!
//! Every reader interaction still works (slicers, cross-highlight, drill, tooltips, the visual
//! header when the report shows it, buttons, the page and bookmark navigators): they are view
//! state (`App::interact`) in every view.

use egui::{Rect, Ui, pos2, vec2};
use serde_json::{Value, json};

use crate::App;
use crate::app::Tab;
use crate::icons::Icon;
use crate::keyboard::Section;
use crate::panes::Pane;
use crate::theme::{self, Tokens};
use crate::widgets;

/// How much of the app's window shows around the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Chrome {
    /// The whole app.
    #[default]
    Full,
    /// The viewer: the report with what a reader uses, nothing that edits.
    Viewer,
    /// The report page alone; `tabs`: the page tabs under it; `fixed`: chosen by the page's URL
    /// (an embedding page), so there is no way out of it.
    Report { tabs: bool, fixed: bool },
}

impl Chrome {
    /// A reading view (the viewer or the report alone).
    pub fn reading(self) -> bool {
        self != Chrome::Full
    }
}

/// The reading view the app URL's query asks for (`?embed=1&tabs=0&page=Overview`): `None`
/// without `embed=1`. `tabs` defaults to on; `page` is a page's name or display name,
/// percent-decoded (`+` is a space), at most 200 characters.
pub fn from_query(query: &str) -> Option<(Chrome, Option<String>)> {
    let q = query.strip_prefix('?').unwrap_or(query);
    let mut embed = false;
    let mut tabs = true;
    let mut page = None;
    for kv in q.split('&').take(64) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        match k {
            "embed" => embed = matches!(v, "1" | "true"),
            "tabs" => tabs = !matches!(v, "0" | "false"),
            "page" => {
                page = percent_decode(v)
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty() && p.chars().count() <= 200);
            }
            _ => {}
        }
    }
    embed.then_some((Chrome::Report { tabs, fixed: true }, page))
}

/// `%XX` and `+` decoded; `None` for a broken escape or text that is not UTF-8.
pub fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        match b {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = bytes.get(i.checked_add(1)?..i.checked_add(3)?)?;
                let hex = std::str::from_utf8(hex).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i = i.checked_add(2)?;
            }
            _ => out.push(b),
        }
        i = i.checked_add(1)?;
    }
    String::from_utf8(out).ok()
}

/// A server's reader goes to the viewer, from any view but the report alone (docs/dev/embedding.md),
/// when the server says who the caller is (`Update::Connected`).
pub fn on_access(app: &mut App) {
    if app.access.as_deref() == Some("reader") && app.chrome == Chrome::Full {
        app.chrome = Chrome::Viewer;
    }
}

/// Whether the window's caller may leave the viewer for the editor (an editor or an owner, or a
/// local file): a server's reader may not, nor may a page whose server runs no command
/// (`bicraft-cli view`), unless an agent drives the window through the control channel.
pub fn may_edit(app: &App) -> bool {
    app.access.as_deref() != Some("reader") && (!app.shell.no_commands || app.control.attached())
}

/// Goes to `chrome`; a reader never goes back to the full app.
pub fn set(app: &mut App, chrome: Chrome) {
    if chrome == Chrome::Full && !may_edit(app) {
        return;
    }
    if let Chrome::Report { fixed: true, .. } = app.chrome {
        return;
    }
    app.chrome = chrome;
    app.panes.filters_asked = false;
    if chrome.reading() {
        // the reading views show the report: no other view, no editing selection or dialog
        app.show_tab(Tab::Report);
        app.backstage = None;
        app.palette = None;
        app.form = None;
    }
    let l = app.lang;
    app.status = match chrome {
        Chrome::Full => l.t("Editing view", "Vue d'édition"),
        Chrome::Viewer => l.t("Reading view", "Mode lecture"),
        Chrome::Report { .. } => l.t("Report only: Esc goes back", "Rapport seul : Échap pour revenir"),
    }
    .to_string();
}

/// The page the app URL named (`page=`), once the report is there: found by name, then by display
/// name (ignoring case), and shown; an unknown name leaves the report's own page.
pub fn apply_start_page(app: &mut App) {
    let Some(wanted) = app.start_page.clone() else {
        return;
    };
    let Some(loaded) = &app.loaded else { return };
    let pages = crate::page_tabs::tab_pages(&loaded.snap);
    if pages.is_empty() {
        return;
    }
    app.start_page = None;
    let found = pages
        .iter()
        .find(|p| p.name == wanted)
        .or_else(|| pages.iter().find(|p| p.label.eq_ignore_ascii_case(&wanted)))
        .map(|p| p.name.clone());
    let active = loaded
        .snap
        .pointer("/report/active_page")
        .and_then(Value::as_str)
        .map(str::to_string);
    match found {
        Some(name) if active.as_deref() != Some(name.as_str()) => {
            app.interact(json!({"action": "page", "page": name}));
        }
        Some(_) => {}
        None => {
            app.status = crate::tr!(
                app.lang,
                "No page named {name}: the report's own page is shown",
                "Aucune page nommée {name} : la page du rapport est affichée",
                name = wanted
            );
        }
    }
}

/// The View tab's Reading views group (pure view state): Reading view and Report only.
pub fn view_group(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let mut go = None;
    widgets::rows(ui, |ui| {
        let r = widgets::small_button(ui, Icon::Eye, l.t("Reading view", "Mode lecture"), true, false)
            .on_hover_text(l.t(
                "See the report as its readers do: no editing tools",
                "Voir le rapport comme ses lecteurs : sans outils d'édition",
            ));
        if r.clicked() {
            go = Some(Chrome::Viewer);
        }
        let r = widgets::small_button(ui, Icon::Focus, l.t("Report only", "Rapport seul"), true, false)
            .on_hover_text(l.t(
                "The report page alone in the window (Esc goes back)",
                "La page du rapport seule dans la fenêtre (Échap pour revenir)",
            ));
        if r.clicked() {
            go = Some(Chrome::Report {
                tabs: true,
                fixed: false,
            });
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            crate::play::controls(app, ui, false);
        });
    });
    if let Some(c) = go {
        set(app, c);
    }
}

/// A button of the viewer's toolbar: its icon and words, the icon alone in a small window (its
/// words are then its tooltip; its name either way).
fn tool(ui: &mut Ui, small: bool, icon: Icon, label: &str, enabled: bool, on: bool) -> egui::Response {
    if small {
        widgets::icon_toggle(ui, icon, label, enabled, on)
    } else {
        widgets::small_button(ui, icon, label, enabled, on)
    }
}

/// What a server keeps of this reader's view between visits (`view.kept`, docs/dev/auth.md, "The
/// viewer in a browser"); `None` where nothing is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    /// The view differs from the report's own state.
    pub changed: bool,
    /// It opened as the reader left it on an earlier visit.
    pub restored: bool,
}

pub fn kept(app: &App) -> Option<Kept> {
    let v = app.loaded.as_ref()?.snap.pointer("/view/kept")?;
    let on = |k: &str| v.get(k).and_then(Value::as_bool);
    Some(Kept {
        changed: on("changed")?,
        restored: on("restored")?,
    })
}

/// The way back to the report as its author saved it, and, in a view that opened as the reader
/// left it, the words that say so. True when the button was clicked.
fn reset_view(l: crate::i18n::Lang, ui: &mut Ui, small: bool, ask: bool, kept: Kept, t: &Tokens) -> bool {
    let label = l.t("Reset view", "Réinitialiser la vue");
    let clicked = tool(ui, small, Icon::Undo, label, ask && kept.changed, false)
        .on_hover_text(l.t(
            "Show the report as its author saved it: your page, slicers and filters are forgotten",
            "Afficher le rapport comme son auteur l'a enregistré : votre page, vos segments et vos filtres sont oubliés",
        ))
        .clicked();
    let said = if kept.restored {
        l.t("Shown as you left it", "Affiché comme vous l'avez laissé")
    } else {
        ""
    };
    // drawn even when empty, so that a screen reader knows the region before it speaks
    let r = ui.label(egui::RichText::new(said).font(theme::font(12.0)).color(t.text));
    crate::keyboard::live_region(ui.ctx(), r.id, said);
    clicked
}

/// The viewer's toolbar under the title row: the reader's actions, nothing that edits.
pub fn toolbar(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let small = crate::panes::over_page(app);
    let mut act: Option<Act> = None;
    let r = egui::Panel::top("bicraft-viewer-toolbar")
        .exact_size(34.0)
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(10, 0)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if may_edit(app) {
                    let r = tool(ui, small, Icon::Edit, l.t("Edit report", "Modifier le rapport"), true, false)
                        .on_hover_text(l.t("Back to the editing tools", "Revenir aux outils d'édition"));
                    if r.clicked() {
                        act = Some(Act::Chrome(Chrome::Full));
                    }
                    ui.separator();
                } else if app.shell.no_commands {
                    for (tab, icon, label) in [
                        (Tab::Report, Icon::Page, l.t("Report", "Rapport")),
                        (Tab::Model, Icon::Model, l.t("Model", "Modèle")),
                    ] {
                        let r = tool(ui, small, icon, label, true, app.tab == tab);
                        widgets::switches(&r, app.tab == tab);
                        if r.clicked() {
                            act = Some(Act::Tab(tab));
                        }
                    }
                    ui.separator();
                }
                if app.tab != Tab::Report {
                    return;
                }
                if crate::panes::filters_offered(app) {
                    let on = crate::panes::shown(app, Pane::Filters);
                    let r = tool(ui, small, Icon::Filter, l.t("Filters", "Filtres"), true, on)
                        .on_hover_text(l.t("Show or hide the Filters pane", "Afficher ou masquer le volet Filtres"));
                    widgets::switches(&r, on);
                    if r.clicked() {
                        act = Some(Act::Filters);
                    }
                }
                let on = crate::panes::shown(app, Pane::Bookmarks);
                let r = tool(ui, small, Icon::Pin, l.t("Bookmarks", "Signets"), true, on)
                    .on_hover_text(l.t("Show or hide the Bookmarks pane", "Afficher ou masquer le volet Signets"));
                widgets::switches(&r, on);
                if r.clicked() {
                    act = Some(Act::Bookmarks);
                }
                let st = crate::view_as::state(app);
                let on = crate::view_as::current(app).is_some();
                let r = tool(ui, small, Icon::Lock, l.t("View as", "Afficher en tant que"), st.is_ok(), on);
                let tip = match &st {
                    Ok(()) => l
                        .t(
                            "See the report as the members of roles see it (row-level security)",
                            "Voir le rapport comme le voient les membres de rôles (sécurité au niveau des lignes)",
                        )
                        .to_string(),
                    Err(why) => why.clone(),
                };
                if r.on_hover_text(tip).clicked() && st.is_ok() {
                    act = Some(Act::ViewAs);
                }
                ui.separator();
                // (a viewer that takes no click asks its server nothing)
                let ask = !app.shell.view_only;
                let or_why = |tip: &'static str| if ask { tip } else { crate::follow::reason(l) };
                let r = tool(ui, small, Icon::Export, l.t("Export to PDF", "Exporter en PDF"), ask, false)
                    .on_hover_text(or_why(l.t("Export the report's pages to a PDF file", "Exporter les pages du rapport dans un fichier PDF")));
                if r.clicked() {
                    act = Some(Act::Task(crate::backstage::Task::Pdf));
                }
                let r = tool(ui, small, Icon::Print, l.t("Print", "Imprimer"), ask, false)
                    .on_hover_text(or_why(l.t("Print the report's pages", "Imprimer les pages du rapport")));
                if r.clicked() {
                    act = Some(Act::Task(crate::backstage::Task::Print));
                }
                ui.separator();
                let r = tool(ui, small, Icon::Focus, l.t("Report only", "Rapport seul"), true, false)
                    .on_hover_text(l.t(
                        "The report page alone in the window (Esc goes back)",
                        "La page du rapport seule dans la fenêtre (Échap pour revenir)",
                    ));
                if r.clicked() {
                    act = Some(Act::Chrome(Chrome::Report {
                        tabs: true,
                        fixed: false,
                    }));
                }
                crate::play::controls(app, ui, small);
                if let Some(k) = kept(app) {
                    ui.separator();
                    if reset_view(l, ui, small, ask, k, &t) {
                        act = Some(Act::Reset);
                    }
                }
            });
        });
    crate::keyboard::section(app, ui, Section::Ribbon, r.response.rect);
    if let Some(act) = act {
        run(app, act, false);
    }
}

fn run(app: &mut App, act: Act, phone: bool) {
    match act {
        Act::Chrome(c) => set(app, c),
        Act::Tab(tab) => app.show_tab(tab),
        Act::Filters => {
            if crate::panes::shown(app, Pane::Filters) {
                crate::panes::close_pane(app, Pane::Filters);
            } else {
                crate::panes::open_pane(app, Pane::Filters);
            }
        }
        Act::Bookmarks => {
            if crate::panes::shown(app, Pane::Bookmarks) {
                crate::panes::close_pane(app, Pane::Bookmarks);
            } else {
                crate::panes::open_pane(app, Pane::Bookmarks);
            }
        }
        Act::ViewAs => crate::view_as::open(app),
        Act::Reset => app.interact(json!({"action": "reset"})),
        // (the File view, where a wider window picks the pages, has no room on a phone: the whole report)
        Act::Task(task) if app.shell.view_exports && phone => {
            let pages = json!(frame_page_names(app));
            let action = if matches!(task, crate::backstage::Task::Print) {
                crate::actions::view_print(pages, false)
            } else {
                crate::actions::view_export_pdf(pages, false, false, false)
            };
            send_export(app, action);
        }
        Act::Task(task) => {
            let mut bs = crate::backstage::Backstage::new(crate::backstage::Page::Export);
            bs.task = task;
            app.backstage = Some(bs);
        }
    }
}

/// What a phone's Share gives: the report's address, its pages as a file or on paper, the file itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Share {
    Pdf,
    Print,
    File,
    /// The report's address on its server.
    Address,
}

/// What this window may give away, with its icon and its name: what neither the server nor the reader's
/// role allows is not there.
pub(crate) fn shared(app: &App) -> Vec<(Share, Icon, &'static str)> {
    let l = app.lang;
    let mut out = Vec::new();
    if crate::phone_home::link(app).is_some() {
        out.push((
            Share::Address,
            Icon::Link,
            l.t("Copy the address", "Copier l'adresse"),
        ));
    }
    // (a viewer that takes no click asks its server nothing)
    if !app.shell.view_only {
        if frame_refusal(app, "report.export_pdf").is_none() {
            out.push((Share::Pdf, Icon::Export, l.t("Export to PDF", "Exporter en PDF")));
        }
        if frame_refusal(app, "report.print").is_none() {
            out.push((Share::Print, Icon::Print, l.t("Print", "Imprimer")));
        }
    }
    if crate::title_row::saved_path(app).is_some() {
        out.push((Share::File, Icon::Save, l.t("Download", "Télécharger")));
    }
    out
}

/// Does what was chosen in Share.
pub(crate) fn share(app: &mut App, what: Share) {
    match what {
        Share::Pdf => run(app, Act::Task(crate::backstage::Task::Pdf), true),
        Share::Print => run(app, Act::Task(crate::backstage::Task::Print), true),
        Share::File => crate::title_row::download(app),
        Share::Address => {
            if let Some(link) = crate::phone_home::link(app) {
                app.copy_out = Some(link);
                app.status = app
                    .lang
                    .t(
                        "Address copied. Whoever opens it signs in first.",
                        "Adresse copiée. Qui l'ouvre doit d'abord se connecter.",
                    )
                    .to_string();
            }
        }
    }
}

/// What the toolbar offers, as entries of the menu of a window as narrow as a phone
/// ([`crate::phone::more`]); true when one was chosen.
pub(crate) fn menu(app: &mut App, ui: &mut Ui) -> bool {
    let l = app.lang;
    let mut act: Option<Act> = None;
    let mut entry = |ui: &mut Ui, icon, label: &str, st: &Result<(), String>, on: bool, a: Act| {
        let r = widgets::small_button(ui, icon, label, st.is_ok(), on);
        let clicked = r.clicked() && st.is_ok();
        if let Err(why) = st {
            r.on_hover_text(why);
        }
        if clicked {
            act = Some(a);
        }
    };
    let ok = Ok(());
    if may_edit(app) {
        let label = l.t("Edit report", "Modifier le rapport");
        entry(ui, Icon::Edit, label, &ok, false, Act::Chrome(Chrome::Full));
    } else if app.shell.no_commands {
        for (tab, icon, label) in [
            (Tab::Report, Icon::Page, l.t("Report", "Rapport")),
            (Tab::Model, Icon::Model, l.t("Model", "Modèle")),
        ] {
            entry(ui, icon, label, &ok, app.tab == tab, Act::Tab(tab));
        }
    }
    if app.tab == Tab::Report {
        // (a viewer that takes no click asks its server nothing)
        let ask = if app.shell.view_only {
            Err(crate::follow::reason(l).to_string())
        } else {
            Ok(())
        };
        if let Some(k) = kept(app) {
            let st = if k.changed {
                ask.clone()
            } else {
                Err(l.t("Nothing to reset", "Rien à réinitialiser").to_string())
            };
            let label = l.t("Reset view", "Réinitialiser la vue");
            entry(ui, Icon::Undo, label, &st, false, Act::Reset);
        }
        let st = crate::view_as::state(app);
        let on = crate::view_as::current(app).is_some();
        let label = l.t("View as", "Afficher en tant que");
        entry(ui, Icon::Lock, label, &st, on, Act::ViewAs);
        // (at the foot of an upright phone, under Share)
        if !crate::phone_foot::holds(app, ui.ctx()) {
            let label = l.t("Export to PDF", "Exporter en PDF");
            entry(
                ui,
                Icon::Export,
                label,
                &ask,
                false,
                Act::Task(crate::backstage::Task::Pdf),
            );
            let label = l.t("Print", "Imprimer");
            entry(
                ui,
                Icon::Print,
                label,
                &ask,
                false,
                Act::Task(crate::backstage::Task::Print),
            );
        }
        let alone = Chrome::Report {
            tabs: true,
            fixed: false,
        };
        let label = l.t("Report only", "Rapport seul");
        entry(ui, Icon::Focus, label, &ok, false, Act::Chrome(alone));
    }
    match act {
        Some(a) => {
            run(app, a, true);
            true
        }
        None => false,
    }
}

enum Act {
    Chrome(Chrome),
    Tab(Tab),
    Filters,
    Bookmarks,
    ViewAs,
    Reset,
    Task(crate::backstage::Task),
}

/// What the server says a frame's token lets it export (`view.embed_export`, docs/dev/embedding.md,
/// "Export and print"); `None` outside a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameExports {
    pub pdf: bool,
    pub data: bool,
}

pub fn frame_exports(app: &App) -> Option<FrameExports> {
    let v = app.loaded.as_ref()?.snap.pointer("/view/embed_export")?;
    let on = |k: &str| v.get(k).and_then(Value::as_bool) == Some(true);
    Some(FrameExports {
        pdf: on("pdf"),
        data: on("data"),
    })
}

/// Why command `id` is not available in a frame whose token does not allow that export (the
/// server refuses it whatever the window shows).
pub fn frame_refusal(app: &App, id: &str) -> Option<&'static str> {
    let x = frame_exports(app)?;
    let refused = match id {
        "visual.export_data" => !x.data,
        "report.export_pdf" | "report.print" => !x.pdf,
        _ => false,
    };
    refused.then(|| {
        app.lang.t(
            "this frame does not allow this export",
            "ce cadre n'autorise pas cet export",
        )
    })
}

/// The pages a frame's reader picked for Export to PDF and Print.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FramePages {
    which: Which,
    /// The range typed, as "1-3, 5".
    range: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Which {
    #[default]
    Shown,
    All,
    Range,
}

impl FramePages {
    /// The `pages` of the export, `names` being the pages the reader can pick; `None`: the range is
    /// not one.
    fn pages(&self, names: &[String]) -> Option<Value> {
        match self.which {
            Which::Shown => Some(json!("current")),
            Which::All => Some(json!(names)),
            Which::Range => {
                let picked = page_range(&self.range, names.len())?;
                Some(picked.into_iter().filter_map(|i| names.get(i)).cloned().collect())
            }
        }
    }
}

/// The pages of a range typed as "1-3, 5" (from 1, "2-" to the last of `n`), as indexes in page
/// order, each once; `None` when it is not one or names a page there is not.
fn page_range(text: &str, n: usize) -> Option<Vec<usize>> {
    let mut on = vec![false; n];
    for part in text.split(',') {
        let (from, to) = match part.trim().split_once('-') {
            Some((from, to)) => (from.trim().parse().ok()?, to.trim()),
            None => (part.trim().parse::<usize>().ok()?, part.trim()),
        };
        let to = if to.is_empty() { n } else { to.parse().ok()? };
        for i in on.get_mut(from.checked_sub(1)?..to)? {
            *i = true;
        }
    }
    let picked: Vec<usize> = (0..n).filter(|i| on.get(*i) == Some(&true)).collect();
    (!picked.is_empty()).then_some(picked)
}

/// The pages a frame's reader can pick, by name: those of the page tabs, in their order.
fn frame_page_names(app: &App) -> Vec<String> {
    let active = app.active_page();
    let pages = app
        .loaded
        .as_ref()
        .map(|l| crate::page_tabs::tab_pages(&l.snap))
        .unwrap_or_default();
    pages
        .into_iter()
        .enumerate()
        .filter(|(i, p)| !p.hidden || *i == active)
        .map(|(_, p)| p.name)
        .collect()
}

/// The button that says which pages a frame's Export to PDF and Print take, and its menu.
fn page_choice(l: crate::i18n::Lang, ui: &mut Ui, choice: &mut FramePages, n: usize) {
    let picked = match choice.which {
        Which::Shown => l.t("Pages: the one shown", "Pages : celle affichée").to_string(),
        Which::All => l.t("Pages: all", "Pages : toutes").to_string(),
        Which::Range => {
            crate::tr!(
                l,
                "Pages: {range}",
                "Pages : {range}",
                range = choice.range.trim()
            )
        }
    };
    let r = widgets::small_button(ui, Icon::ChevronDown, &picked, true, false).on_hover_text(l.t(
        "Choose the pages to export or print",
        "Choisir les pages à exporter ou à imprimer",
    ));
    egui::Popup::menu(&r)
        // several settings in one visit: Enter does not close it (crate::keyboard)
        .id(r.id.with("pages"))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.radio_value(
                &mut choice.which,
                Which::Shown,
                l.t("The page shown", "La page affichée"),
            );
            ui.radio_value(
                &mut choice.which,
                Which::All,
                l.t("All pages", "Toutes les pages"),
            );
            ui.horizontal(|ui| {
                ui.radio_value(&mut choice.which, Which::Range, l.t("Pages:", "Pages :"));
                let r = ui
                    .add(
                        crate::text_box::TextEdit::singleline(&mut choice.range)
                            .char_limit(60)
                            .desired_width(120.0)
                            .hint_text("1-3, 5"),
                    )
                    .accessible_name(l.t("Pages to export", "Pages à exporter"));
                if r.changed() {
                    choice.which = Which::Range;
                }
                ui.label(crate::tr!(l, "of {count}", "sur {count}", count = n));
            });
            if choice.which == Which::Range && page_range(&choice.range, n).is_none() {
                ui.label(l.t(
                    "Type page numbers, as 1-3, 5.",
                    "Tapez des numéros de page, comme 1-3, 5.",
                ));
            }
        });
}

/// The report alone, above the page (the viewer's toolbar has its own): in a frame whose token
/// allows it, Export to PDF and Print of the page shown, or of the pages picked; in a view that opened as its reader left
/// it, the way back to the report's own state.
pub fn frame_toolbar(app: &mut App, ui: &mut Ui) {
    let pdf = frame_exports(app).is_some_and(|x| x.pdf);
    let back = kept(app).filter(|k| k.restored);
    if !app.report_loaded() || (!pdf && back.is_none()) {
        return;
    }
    let ask = !app.shell.view_only;
    let mut reset = false;
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let phone = crate::phone::reads(app, ui.ctx());
    let app_chrome = app.chrome;
    // one export at a time
    let idle = !app.cmd.frame_export;
    let names = if pdf { frame_page_names(app) } else { Vec::new() };
    let mut choice = std::mem::take(&mut app.cmd.frame_pages);
    let mut action = None;
    let r = egui::Panel::top("bicraft-frame-toolbar")
        .exact_size(if phone { crate::phone::BAR_H } else { 30.0 })
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(10, 0)),
        )
        .show(ui, |ui| {
            let mut row = |ui: &mut Ui| {
                if let Some(k) = back {
                    reset = reset_view(l, ui, false, ask, k, &t);
                }
                if !pdf {
                    return;
                }
                let pages = choice.pages(&names);
                let (ready, why) = match &pages {
                    None => (
                        false,
                        Some(l.t(
                            "Type page numbers, as 1-3, 5.",
                            "Tapez des numéros de page, comme 1-3, 5.",
                        )),
                    ),
                    Some(_) => (idle, None),
                };
                let label = l.t("Export to PDF", "Exporter en PDF");
                let r = widgets::small_button(ui, Icon::Export, label, ready, false).on_hover_text(
                    why.unwrap_or(l.t(
                        "Export the pages chosen to a PDF file",
                        "Exporter les pages choisies dans un fichier PDF",
                    )),
                );
                if let Some(pages) = pages.clone().filter(|_| r.clicked() && ready) {
                    action = Some(crate::actions::view_export_pdf(pages, false, false, false));
                }
                let r = widgets::small_button(ui, Icon::Print, l.t("Print", "Imprimer"), ready, false)
                    .on_hover_text(
                        why.unwrap_or(l.t("Print the pages chosen", "Imprimer les pages choisies")),
                    );
                if let Some(pages) = pages.filter(|_| r.clicked() && ready) {
                    action = Some(crate::actions::view_print(pages, false));
                }
                if names.len() > 1 {
                    page_choice(l, ui, &mut choice, names.len());
                }
                if let Some(said) = frame_said(app) {
                    ui.add_space(6.0);
                    let words = egui::RichText::new(said).font(theme::font(12.0)).color(t.ok);
                    ui.add(egui::Label::new(words).truncate());
                }
            };
            if phone {
                // what has no room is reached by a finger sideways
                crate::phone::thumbs(ui);
                if !matches!(app_chrome, Chrome::Report { fixed: true, .. }) {
                    // (the way out is at its right)
                    ui.set_max_width(ui.available_width() - 40.0);
                }
                widgets::strip(ui, "bicraft-frame-toolbar", row);
            } else {
                ui.horizontal_centered(&mut row);
            }
        });
    app.cmd.frame_pages = choice;
    crate::keyboard::section(app, ui, Section::Ribbon, r.response.rect);
    if reset {
        app.interact(json!({"action": "reset"}));
    }
    if let Some(action) = action {
        send_export(app, action);
    }
}

/// Sends an Export to PDF or Print to the page's server, which gives the file back.
fn send_export(app: &mut App, mut action: Value) {
    crate::actions::put_scroll(&mut action, &app.scroll);
    app.cmd.frame_said = None;
    app.cmd.frame_export = app.send_then(
        "report.export_pdf",
        |tag| crate::source::Request::Export { tag, action },
        crate::app::Then::FrameExport,
    );
}

/// What the last Export to PDF or Print of a frame gave, while the page it was asked on is shown; a
/// screen reader hears it from the words of the page ([`crate::outline`]), where the name of another page
/// takes its place.
pub fn frame_said(app: &App) -> Option<&str> {
    let (page, said) = app.cmd.frame_said.as_ref()?;
    (*page == app.active_page()).then_some(said.as_str())
}

/// The server answered a frame's Export to PDF or Print (the browser saved or printed the file).
pub fn frame_exported(app: &mut App, result: Result<Value, String>) {
    app.cmd.frame_export = false;
    match result {
        Ok(v) => {
            app.error = None;
            let said = crate::backstage::view_exported(app.lang, &v);
            if app.chrome == Chrome::Viewer {
                app.status = said.unwrap_or_default();
                return;
            }
            app.cmd.frame_said = said.map(|s| (app.active_page(), s));
        }
        Err(e) => app.error = Some(format!("✕ {}", crate::export_dialog::reason(app.lang, &e))),
    }
}

/// The reading views' page tabs: the report's pages a reader sees (hidden pages left out, the
/// page on screen kept), selected by a click, Enter or Space; nothing that edits pages.
pub fn page_tabs(app: &mut App, ui: &mut Ui) {
    let t = Tokens::of(app.prefs.theme);
    if app.loaded.is_none() {
        return;
    }
    let high = if crate::phone::reads(app, ui.ctx()) {
        crate::phone::BAR_H
    } else {
        crate::page_tabs::TABS_H
    };
    let r = egui::Panel::bottom("bicraft-reading-page-tabs")
        .exact_size(high)
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(8, 0)),
        )
        .show(ui, |ui| tabs(app, ui, high));
    crate::keyboard::section(app, ui, Section::PageTabs, r.response.rect);
}

/// The page tabs in a row `high` points high (its own, or the one bar of a phone on its side).
pub(crate) fn tabs(app: &mut App, ui: &mut Ui, high: f32) {
    let t = Tokens::of(app.prefs.theme);
    let Some(loaded) = &app.loaded else { return };
    let pages = crate::page_tabs::tab_pages(&loaded.snap);
    let active = app.active_page();
    let phone = high > crate::page_tabs::TABS_H;
    // a page turned by a swipe has its tab in sight
    let last = egui::Id::unique("bicraft-reading-tab-shown");
    let moved = phone && ui.data(|d| d.get_temp(last)) != Some(active);
    if phone {
        ui.data_mut(|d| d.insert_temp(last, active));
    }
    // the report alone has no status bar, which holds it otherwise
    let alone = app.chrome != Chrome::Viewer;
    let mut show = None;
    egui::ScrollArea::horizontal()
        .id_salt("bicraft-reading-page-tabs")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if alone {
                    crate::follow::button(app, ui);
                }
                for (i, p) in pages.iter().enumerate() {
                    let on = i == active;
                    if p.hidden && !on {
                        continue;
                    }
                    let label = crate::app::clip(&p.label, 40);
                    let font = if on { theme::bold(13.0) } else { theme::font(13.0) };
                    let w = ui.fonts_mut(|f| {
                        f.layout_no_wrap(label.clone(), theme::bold(13.0), t.text)
                            .size()
                            .x
                    });
                    let size = vec2(
                        if phone {
                            (w + 24.0).max(crate::phone::THUMB)
                        } else {
                            w + 24.0
                        },
                        high - if phone { 4.0 } else { 6.0 },
                    );
                    // known by its page: a tab gone since the press moves no click to the next
                    let (_, rect) = ui.allocate_space(size);
                    let id = ui.scope_id().with(("bicraft-reading-tab", &p.name));
                    let resp = ui.interact(rect, id, egui::Sense::click());
                    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &p.label));
                    if on && moved {
                        resp.scroll_to_me(None);
                    }
                    let painter = ui.painter();
                    if on {
                        painter.rect_filled(rect, egui::CornerRadius::same(4), t.card);
                        painter.rect_filled(
                            Rect::from_min_size(
                                rect.left_bottom() - vec2(-6.0, 3.0),
                                vec2(rect.width() - 12.0, 3.0),
                            ),
                            egui::CornerRadius::same(1),
                            t.accent,
                        );
                    } else if resp.hovered() || resp.has_focus() {
                        painter.rect_filled(rect, egui::CornerRadius::same(4), t.hover);
                    }
                    if resp.has_focus() {
                        painter.rect_stroke(
                            rect,
                            egui::CornerRadius::same(4),
                            egui::Stroke::new(1.5, t.ring),
                            egui::StrokeKind::Inside,
                        );
                    }
                    painter.text(
                        pos2(rect.left() + 12.0, rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        &label,
                        font,
                        t.text,
                    );
                    if resp.clicked() && !on {
                        show = Some(p.name.clone());
                    }
                }
            });
        });
    if let Some(name) = show {
        app.interact(json!({"action": "page", "page": name}));
    }
}

/// The keys of a visual in a reading view, which has none of the canvas's editing keys: a table's
/// cells and the data points or the slicer items entered with Ctrl+Right (`crate::point_keys`), and
/// Escape back to the page.
pub fn keys(app: &mut App, ui: &Ui) {
    let ctx = ui.ctx();
    if app.tab != Tab::Report
        || app.shell.view_only
        || app.popup.is_some()
        || app.keyboard.in_dialog()
        || crate::focus::active(app)
    {
        return;
    }
    let on_visual = crate::visual_focus::focused(app, ctx).is_some();
    if ctx.memory(|m| m.focused().is_some()) && !on_visual {
        return;
    }
    if crate::cell_select::keys(app, ui) || crate::point_keys::keys(app, ui) {
        return;
    }
    if on_visual && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        crate::visual_focus::leave(app, ctx);
    }
}

/// The live region of the report-only view and of the File view, which have no status bar to be one: the window's
/// message, for a screen reader only.
pub fn said(app: &App, ui: &Ui) {
    let at = egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(1.0, 1.0));
    let r = ui.interact(at, egui::Id::unique("bicraft-report-said"), egui::Sense::hover());
    crate::keyboard::live_region(ui.ctx(), r.id, &app.status);
}

/// The report-only view's way out on the desktop (not when the page's URL chose it): Esc, or the
/// small button in the window's top right corner.
pub fn exit_control(app: &mut App, ui: &mut Ui) {
    let Chrome::Report { fixed: false, .. } = app.chrome else {
        return;
    };
    let l = app.lang;
    let esc = !ui.ctx().egui_wants_keyboard_input()
        && app.popup.is_none()
        && app.cmd.view_as.is_none()
        && ui.input(|i| i.key_pressed(egui::Key::Escape));
    let label = l.t("Leave report only", "Quitter le rapport seul");
    let screen = ui.ctx().content_rect();
    let phone = crate::phone::reads(app, ui.ctx());
    let mut clicked = false;
    egui::Area::new(egui::Id::unique("bicraft-report-only-exit"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(
            screen.max.x - if phone { 48.0 } else { 34.0 },
            screen.min.y + 6.0,
        ))
        .show(ui.ctx(), |ui| {
            if phone {
                crate::phone::thumbs(ui);
            }
            let r = widgets::icon_toggle(ui, Icon::Close, label, true, false);
            clicked = r.clicked();
        });
    if esc || clicked {
        let back = if may_edit(app) {
            Chrome::Full
        } else {
            Chrome::Viewer
        };
        set(app, back);
    }
}

/// The words of [`ended_view`]: what happened, and what to do.
pub fn ended_words(l: crate::i18n::Lang) -> (&'static str, &'static str) {
    (
        l.t(
            "Your access to this report has ended",
            "Votre accès à ce rapport a pris fin",
        ),
        l.t(
            "Reload the page, or ask the owner of the report for access.",
            "Rechargez la page ou demandez l'accès au propriétaire du rapport.",
        ),
    )
}

/// What the window shows once the caller's access to the report has ended (`App::ended`: an
/// embed token or a sign-in revoked or expired), alone: no data, a plain sentence and what to do,
/// announced through a polite live region.
pub fn ended_view(app: &App, ui: &mut Ui) {
    let t = Tokens::of(app.prefs.theme);
    let (title, what) = ended_words(app.lang);
    egui::CentralPanel::default()
        .frame(
            egui::Frame::NONE
                .fill(t.canvas)
                .inner_margin(egui::Margin::same(24)),
        )
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((ui.available_height() * 0.35).max(0.0));
                let text =
                    |s: &str, font| egui::Label::new(egui::RichText::new(s).font(font).color(t.text)).wrap();
                let r = ui.add(text(title, theme::bold(18.0)));
                crate::keyboard::live_region(ui.ctx(), r.id, &format!("{title}. {what}"));
                ui.add_space(8.0);
                ui.add(text(what, theme::font(14.0)));
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_query_chooses_the_report_only_view() {
        assert_eq!(from_query(""), None);
        assert_eq!(from_query("?page=a"), None);
        assert_eq!(
            from_query("?embed=1"),
            Some((
                Chrome::Report {
                    tabs: true,
                    fixed: true
                },
                None
            ))
        );
        assert_eq!(
            from_query("embed=1&tabs=0&page=Sales%20overview"),
            Some((
                Chrome::Report {
                    tabs: false,
                    fixed: true
                },
                Some("Sales overview".into())
            ))
        );
        assert_eq!(
            from_query("?embed=true&page=Caf%C3%A9+r%C3%A9sum%C3%A9&webgl"),
            Some((
                Chrome::Report {
                    tabs: true,
                    fixed: true
                },
                Some("Café résumé".into())
            ))
        );
        // a broken escape or text that is not UTF-8 names no page
        assert_eq!(from_query("?embed=1&page=%E9").map(|x| x.1), Some(None));
        assert_eq!(from_query("?embed=1&page=%4").map(|x| x.1), Some(None));
    }
}
