//! The window's reading views (docs/embedding.md, gap G162): the viewer a server's readers get,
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
fn percent_decode(s: &str) -> Option<String> {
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

/// A server's reader goes to the viewer, from any view but the report alone (docs/embedding.md),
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
                        if tool(ui, small, icon, label, true, app.tab == tab).clicked() {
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
                    if r.clicked() {
                        act = Some(Act::Filters);
                    }
                }
                let on = crate::panes::shown(app, Pane::Bookmarks);
                let r = tool(ui, small, Icon::Pin, l.t("Bookmarks", "Signets"), true, on)
                    .on_hover_text(l.t("Show or hide the Bookmarks pane", "Afficher ou masquer le volet Signets"));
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
            });
        });
    crate::keyboard::section(app, ui, Section::Ribbon, r.response.rect);
    match act {
        Some(Act::Chrome(c)) => set(app, c),
        Some(Act::Tab(tab)) => app.show_tab(tab),
        Some(Act::Filters) => {
            if crate::panes::shown(app, Pane::Filters) {
                crate::panes::close_pane(app, Pane::Filters);
            } else {
                crate::panes::open_pane(app, Pane::Filters);
            }
        }
        Some(Act::Bookmarks) => {
            if crate::panes::shown(app, Pane::Bookmarks) {
                crate::panes::close_pane(app, Pane::Bookmarks);
            } else {
                crate::panes::open_pane(app, Pane::Bookmarks);
            }
        }
        Some(Act::ViewAs) => crate::view_as::open(app),
        Some(Act::Task(task)) => {
            let mut bs = crate::backstage::Backstage::new(crate::backstage::Page::Export);
            bs.task = task;
            app.backstage = Some(bs);
        }
        None => {}
    }
}

enum Act {
    Chrome(Chrome),
    Tab(Tab),
    Filters,
    Bookmarks,
    ViewAs,
    Task(crate::backstage::Task),
}

/// What the server says a frame's token lets it export (`view.embed_export`, docs/embedding.md,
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

/// A frame whose token allows it: Export to PDF and Print of the page shown, above the report
/// (the reading views' toolbar has its own).
pub fn frame_toolbar(app: &mut App, ui: &mut Ui) {
    if !app.report_loaded() || frame_exports(app).is_none_or(|x| !x.pdf) {
        return;
    }
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    // one export at a time
    let idle = !app.cmd.frame_export;
    let mut action = None;
    let r = egui::Panel::top("bicraft-frame-toolbar")
        .exact_size(30.0)
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(10, 0)),
        )
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let label = l.t("Export to PDF", "Exporter en PDF");
                let r = widgets::small_button(ui, Icon::Export, label, idle, false).on_hover_text(l.t(
                    "Export the page shown to a PDF file",
                    "Exporter la page affichée dans un fichier PDF",
                ));
                if r.clicked() && idle {
                    action = Some(crate::actions::view_export_pdf(
                        json!("current"),
                        false,
                        false,
                        false,
                    ));
                }
                let r = widgets::small_button(ui, Icon::Print, l.t("Print", "Imprimer"), idle, false)
                    .on_hover_text(l.t("Print the page shown", "Imprimer la page affichée"));
                if r.clicked() && idle {
                    action = Some(crate::actions::view_print(json!("current"), false));
                }
            });
        });
    crate::keyboard::section(app, ui, Section::Ribbon, r.response.rect);
    if let Some(mut action) = action {
        crate::actions::put_scroll(&mut action, &app.scroll);
        app.cmd.frame_export = app.send_then(
            "report.export_pdf",
            |tag| crate::source::Request::Export { tag, action },
            crate::app::Then::FrameExport,
        );
    }
}

/// The server answered a frame's Export to PDF or Print (the browser saved or printed the file).
pub fn frame_exported(app: &mut App, result: Result<Value, String>) {
    app.cmd.frame_export = false;
    match result {
        Ok(_) => app.error = None,
        Err(e) => app.error = Some(format!("✕ {}", crate::export_dialog::reason(app.lang, &e))),
    }
}

/// The reading views' page tabs: the report's pages a reader sees (hidden pages left out, the
/// page on screen kept), selected by a click, Enter or Space; nothing that edits pages.
pub fn page_tabs(app: &mut App, ui: &mut Ui) {
    let t = Tokens::of(app.prefs.theme);
    let Some(loaded) = &app.loaded else { return };
    let pages = crate::page_tabs::tab_pages(&loaded.snap);
    let active = app.active_page();
    // the report alone has no status bar, which holds it otherwise
    let alone = app.chrome != Chrome::Viewer;
    let mut show = None;
    let r = egui::Panel::bottom("bicraft-reading-page-tabs")
        .exact_size(crate::page_tabs::TABS_H)
        .frame(
            egui::Frame::NONE
                .fill(t.chrome)
                .inner_margin(egui::Margin::symmetric(8, 0)),
        )
        .show(ui, |ui| {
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
                            let (rect, resp) = ui.allocate_exact_size(
                                vec2(w + 24.0, crate::page_tabs::TABS_H - 6.0),
                                egui::Sense::click(),
                            );
                            resp.widget_info(|| {
                                egui::WidgetInfo::selected(egui::Role::Button, true, on, &p.label)
                            });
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
        });
    crate::keyboard::section(app, ui, Section::PageTabs, r.response.rect);
    if let Some(name) = show {
        app.interact(json!({"action": "page", "page": name}));
    }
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
    let mut clicked = false;
    egui::Area::new(egui::Id::unique("bicraft-report-only-exit"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(screen.max.x - 34.0, screen.min.y + 6.0))
        .show(ui.ctx(), |ui| {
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
