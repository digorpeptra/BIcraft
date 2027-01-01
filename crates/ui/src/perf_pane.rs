//! The Performance analyzer pane (ROADMAP review lot 14), as Power BI Desktop's: Start recording,
//! Refresh visuals, Stop, Clear and Export at its top, then one row per visual evaluated with its
//! total time, which unrolls to BIcraft's evaluation time, the render time, Copy query and the
//! query detail ([`crate::query_detail`]: BIcraft's column-store requests and the rest of its
//! evaluation).
//!
//! Every button runs an engine command (`perf.*`, AGENTS.md §9): the recording lives in the
//! session; the pane only keeps the last `perf.results` it read, which rows are unrolled and the
//! render it waits for. The times are BIcraft's own: its evaluator's (`evaluation_ms`, measured
//! by the engine) and its renderer's draw call of each visual (`render_ms`, measured by
//! `bicraft-render` where the page is drawn, the browser included, and handed back with
//! `perf.render`: after Refresh visuals, and for the visuals the viewer evaluates while a
//! recording runs, named by the snapshot's `perf.unrendered`).

use std::collections::BTreeSet;
use std::sync::Arc;

use bicraft_render::PageImage;
use egui::{RichText, Stroke, Ui};
use serde_json::{Map, Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Then, clip};
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::theme::Tokens;
use crate::widgets::{self, Why};

/// The commands the pane runs (the coverage test reads it).
pub const COMMANDS: &[&str] = &[
    "perf.results",
    "perf.start",
    "perf.refresh",
    "perf.stop",
    "perf.clear",
    "perf.export",
    "perf.render",
    "perf.measures",
];

/// The file Export writes where the shell has no Save dialog (the browser: a workspace file,
/// then downloaded).
pub const EXPORT_NAME: &str = "performance-analyzer.json";

/// The pane's state, per document.
#[derive(Debug, Default)]
pub struct PerfUi {
    /// The pane is shown.
    pub open: bool,
    /// The last `perf.results` read.
    pub results: Option<Value>,
    /// The measures timed last (`perf.measures`), the slowest first.
    pub measures: Option<Value>,
    /// The last error of a `perf.*` command.
    pub error: Option<String>,
    /// The events unrolled, by `seq`.
    pub expanded: BTreeSet<u64>,
    /// Where the last export went, or why it failed.
    pub exported: Option<Result<String, String>>,
    /// A refresh whose page is drawn again: its render times go back to the engine.
    awaiting: Option<Await>,
    /// The snapshot whose drawing's render times went back already (the viewer's own
    /// evaluations, named by the snapshot's `perf.unrendered`).
    viewed_seq: Option<u64>,
}

#[derive(Debug)]
struct Await {
    page: String,
    index: usize,
    /// The page's image before the refresh (a newer one is the refresh's).
    before: Option<Arc<PageImage>>,
    visuals: Vec<String>,
}

/// Whether the shown page's image is not `before`.
fn is_new(before: Option<&Arc<PageImage>>, now: &Arc<PageImage>) -> bool {
    before.is_none_or(|b| !Arc::ptr_eq(b, now))
}

/// A `perf.*` command from the ribbon, a menu, the palette or the control channel: the pane runs
/// it (and opens). `perf.results` (the ribbon's Performance analyzer) toggles the pane.
pub fn intercept(app: &mut App, id: &str, params: &Value) -> bool {
    if !COMMANDS.contains(&id) || !app.has_doc() {
        return false;
    }
    match id {
        "perf.results" => {
            // open but waiting for room: shown, not closed
            app.cmd.perf.open = !crate::panes::shown(app, crate::panes::Pane::Perf);
            if app.cmd.perf.open {
                fetch(app);
            }
        }
        "perf.export" if params.get("out").is_none() => {
            app.cmd.perf.open = true;
            export(app);
        }
        "perf.refresh" => {
            app.cmd.perf.open = true;
            refresh(app, params.clone());
        }
        _ => {
            app.cmd.perf.open = true;
            send(app, id, params.clone());
        }
    }
    if app.cmd.perf.open {
        crate::panes::raise(app, crate::panes::Pane::Perf);
    }
    true
}

fn cmd_id(id: &str) -> Option<&'static str> {
    COMMANDS.iter().copied().find(|c| *c == id)
}

fn send(app: &mut App, id: &str, params: Value) {
    if let Some(id) = cmd_id(id) {
        app.cmd.perf.error = None;
        app.run(Call { id, params }, Then::Perf(id));
    }
}

/// Reads the recording again.
pub(crate) fn fetch(app: &mut App) {
    app.run(
        Call {
            id: "perf.results",
            // every storage request: the pane lists them
            params: json!({"requests": true}),
        },
        Then::Perf("perf.results"),
    );
}

/// Refresh visuals: the page shown (unless `params` names one), evaluated afresh.
fn refresh(app: &mut App, mut params: Value) {
    if params.get("page").is_none() {
        let page = app.page_names().get(app.active_page()).map(|p| p.0.clone());
        let mut m = params.as_object().cloned().unwrap_or_default();
        if let Some(p) = page {
            m.insert("page".into(), json!(p));
        }
        params = Value::Object(m);
    }
    send(app, "perf.refresh", params);
}

/// `perf.export` to `out`.
fn export_call(out: String) -> Call {
    Call {
        id: "perf.export",
        params: json!({"out": out}),
    }
}

/// Export: the Save dialog's file, else a workspace file downloaded.
fn export(app: &mut App) {
    app.cmd.perf.exported = None;
    if app.shell.pick_save.is_some() {
        export_to(app, true);
    } else if app.shell.download.is_some() {
        app.run(
            export_call(EXPORT_NAME.to_string()),
            Then::Download("perf.export", EXPORT_NAME.to_string()),
        );
    } else {
        app.run(export_call(EXPORT_NAME.to_string()), Then::Perf("perf.export"));
    }
}

/// Export's Save dialog, started when `go`: the file chosen gets `perf.export` on the frame it
/// is chosen (every frame while the pane is open).
fn export_to(app: &mut App, go: bool) {
    let l = app.lang;
    let title = l.t(
        "Export the Performance analyzer",
        "Exporter l'Analyseur de performances",
    );
    let key = egui::Id::unique("perf.export");
    if let Some(to) = app.pick_save_at(key, go, title, EXPORT_NAME, &["json"]) {
        app.run(export_call(to.display().to_string()), Then::Perf("perf.export"));
    }
}

/// The answer of a `perf.*` command the pane ran.
pub fn answer(app: &mut App, id: &'static str, r: Result<Value, String>) {
    let v = match r {
        Ok(v) => v,
        Err(e) => {
            app.cmd.perf.error = Some(clip(&e, 600));
            if id == "perf.export" {
                app.cmd.perf.exported = Some(Err(e));
            }
            return;
        }
    };
    match id {
        "perf.results" => app.cmd.perf.results = Some(v),
        "perf.measures" => app.cmd.perf.measures = Some(v),
        "perf.refresh" => {
            awaiting_render(app, &v);
            fetch(app);
        }
        "perf.export" => {
            let path = v.get("path").and_then(Value::as_str).unwrap_or_default();
            app.cmd.perf.exported = Some(Ok(path.to_string()));
        }
        _ => fetch(app),
    }
}

/// After a refresh, the page is drawn again; its render times are taken from that drawing.
fn awaiting_render(app: &mut App, v: &Value) {
    let Some(page) = v.get("page").and_then(Value::as_str) else {
        return;
    };
    let Some(index) = app.page_names().iter().position(|p| p.0 == page) else {
        return;
    };
    let visuals: Vec<String> = v
        .get("visuals")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("visual").and_then(Value::as_str).map(str::to_string))
        .collect();
    let before = match &app.shown {
        Some((k, Ok(img))) if k.page == index => Some(Arc::clone(img)),
        _ => None,
    };
    if let Some(p) = app.pages.as_mut() {
        p.forget(index);
    }
    app.cmd.perf.awaiting = Some(Await {
        page: page.to_string(),
        index,
        before,
        visuals,
    });
}

/// The render times of the drawing of the page shown, handed to the engine: after Refresh
/// visuals, the refreshed page's once it is drawn again; else, while a recording runs, those of
/// the visuals the snapshot names as evaluated by the viewer and still without a render time.
fn collect_render(app: &mut App) {
    if app.cmd.perf.awaiting.is_some() {
        collect_refreshed(app);
    } else {
        collect_viewed(app);
    }
}

/// The viewer's own evaluations (`perf.unrendered` of the snapshot shown): once per snapshot,
/// from the first drawing of it.
fn collect_viewed(app: &mut App) {
    let (Some((k, Ok(img))), Some(loaded)) = (&app.shown, &app.loaded) else {
        return;
    };
    if k.seq != loaded.seq || app.cmd.perf.viewed_seq == Some(k.seq) {
        return;
    }
    let Some(unrendered) = loaded.snap.pointer("/perf/unrendered") else {
        return;
    };
    let seq = k.seq;
    let Some(page) = app.page_names().get(k.page).map(|p| p.0.clone()) else {
        return;
    };
    let waiting: Vec<&str> = unrendered
        .get(&page)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut times = Map::new();
    for n in &img.visuals {
        if let Some(ms) = n.render_ms
            && waiting.contains(&n.name.as_str())
        {
            times.insert(n.name.clone(), json!(ms));
        }
    }
    app.cmd.perf.viewed_seq = Some(seq);
    if !times.is_empty() && crate::ribbon::state(app, "perf.render").is_ok() {
        send(app, "perf.render", json!({"page": page, "times": times}));
    }
}

/// After Refresh visuals: the refreshed page's times, once it is drawn again.
fn collect_refreshed(app: &mut App) {
    let Some(a) = &app.cmd.perf.awaiting else {
        return;
    };
    let Some((k, Ok(img))) = &app.shown else {
        return;
    };
    if k.page != a.index || !is_new(a.before.as_ref(), img) {
        return;
    }
    let mut times = Map::new();
    for n in &img.visuals {
        if let Some(ms) = n.render_ms
            && a.visuals.contains(&n.name)
        {
            times.insert(n.name.clone(), json!(ms));
        }
    }
    let page = a.page.clone();
    app.cmd.perf.awaiting = None;
    if !times.is_empty() {
        send(app, "perf.render", json!({"page": page, "times": times}));
    }
}

/// Milliseconds as the pane shows them: one decimal, a comma in French.
pub fn ms_text(ms: f64, l: Lang) -> String {
    l.decimals(format!("{ms:.1}"))
}

/// The name a row shows: the visual's title in the snapshot, else its type and name.
fn row_name(app: &App, e: &Value) -> String {
    let page = e.get("page").and_then(Value::as_str).unwrap_or_default();
    let visual = e.get("visual").and_then(Value::as_str).unwrap_or_default();
    let title = crate::rich::snap_visual(app, page, visual)
        .and_then(|v| v.get("title").and_then(Value::as_str).map(str::to_string))
        .filter(|t| !t.trim().is_empty());
    match title {
        Some(t) => t,
        None => {
            let ty = e.get("visual_type").and_then(Value::as_str).unwrap_or("visual");
            format!("{ty} ({visual})")
        }
    }
}

/// The pane's width when it first opens.
pub(crate) const WIDTH: f32 = 300.0;

/// Draws the pane (Report view), left of the other panes, when it is open and has room
/// (`crate::panes`), `max` wide at most; returns its width.
pub fn show(app: &mut App, ui: &mut Ui, frame: egui::Frame, max: f32) -> Option<f32> {
    collect_render(app);
    if !crate::panes::shown(app, crate::panes::Pane::Perf) {
        return None;
    }
    let r = egui::Panel::right("bicraft-perf-pane")
        .resizable(true)
        .default_size(WIDTH)
        .size_range(*crate::prefs::PANE_WIDTHS.start()..=max)
        .frame(frame)
        .show(ui, |ui| pane(app, ui));
    Some(r.response.rect.width())
}

fn pane(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(l.t("Performance analyzer", "Analyseur de performances"))
                .font(crate::theme::bold(16.0))
                .color(t.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let tip = l.t(
                "Close the Performance analyzer",
                "Fermer l'Analyseur de performances",
            );
            if widgets::icon_toggle(ui, Icon::Close, tip, true, false).clicked() {
                app.cmd.perf.open = false;
            }
        });
    });
    let recording = app
        .cmd
        .perf
        .results
        .as_ref()
        .and_then(|r| r.get("recording"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let can = |app: &App, id: &str| crate::ribbon::state(app, id).is_ok();
    let mut run: Option<&'static str> = None;
    ui.horizontal_wrapped(|ui| {
        if recording {
            if widgets::small_button(
                ui,
                Icon::Close,
                l.t("Stop", "Arrêter"),
                can(app, "perf.stop"),
                false,
            )
            .why_state(l, &crate::ribbon::state(app, "perf.stop"))
            .clicked()
            {
                run = Some("perf.stop");
            }
        } else if widgets::small_button(
            ui,
            Icon::Play,
            l.t("Start recording", "Démarrer l'enregistrement"),
            can(app, "perf.start"),
            false,
        )
        .why_state(l, &crate::ribbon::state(app, "perf.start"))
        .clicked()
        {
            run = Some("perf.start");
        }
        let r = widgets::small_button(
            ui,
            Icon::Reload,
            l.t("Refresh visuals", "Actualiser les visuels"),
            recording && can(app, "perf.refresh"),
            false,
        );
        let r = if recording {
            r.why_state(l, &crate::ribbon::state(app, "perf.refresh"))
        } else {
            r.on_hover_text(l.t("Start a recording first", "Démarrez d'abord un enregistrement"))
        };
        if r.clicked() {
            run = Some("perf.refresh");
        }
        if widgets::small_button(
            ui,
            Icon::Measure,
            l.t("Time the measures", "Chronométrer les mesures"),
            can(app, "perf.measures"),
            false,
        )
        .why_state(l, &crate::ribbon::state(app, "perf.measures"))
        .clicked()
        {
            run = Some("perf.measures");
        }
        if widgets::small_button(
            ui,
            Icon::Delete,
            l.t("Clear", "Effacer"),
            can(app, "perf.clear"),
            false,
        )
        .why_state(l, &crate::ribbon::state(app, "perf.clear"))
        .clicked()
        {
            run = Some("perf.clear");
        }
        if widgets::small_button(
            ui,
            Icon::Export,
            l.t("Export", "Exporter"),
            can(app, "perf.export"),
            false,
        )
        .why_state(l, &crate::ribbon::state(app, "perf.export"))
        .clicked()
        {
            run = Some("perf.export");
        }
    });
    match run {
        Some("perf.refresh") => refresh(app, json!({})),
        Some("perf.export") => export(app),
        Some("perf.clear") => {
            app.cmd.perf.measures = None;
            send(app, "perf.clear", json!({}));
        }
        Some(id) => send(app, id, json!({})),
        None => {}
    }
    export_to(app, false);
    // the state in words, not by colour alone
    let state = if recording {
        RichText::new(format!("● {}", l.t("Recording", "Enregistrement en cours"))).color(t.err_text)
    } else {
        RichText::new(l.t("Not recording", "Pas d'enregistrement")).color(t.text_dim)
    };
    ui.label(state);
    if let Some(e) = &app.cmd.perf.error {
        ui.label(RichText::new(format!("✕ {e}")).color(t.err_text));
    }
    if let Some(Ok(p)) = &app.cmd.perf.exported {
        ui.label(RichText::new(crate::tr!(l, "✓ Exported to {p}", "✓ Exporté vers {p}", p)).color(t.ok));
    }
    ui.add_space(4.0);
    ui.label(
        RichText::new(l.t("Times in milliseconds", "Temps en millisecondes"))
            .small()
            .color(t.text_dim),
    );
    ui.separator();
    let events: Vec<Value> = app
        .cmd
        .perf
        .results
        .as_ref()
        .and_then(|r| r.get("events"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let measures = app.cmd.perf.measures.clone();
    if let Some(v) = &measures {
        measures_timed(ui, v, l, &t);
    }
    if events.is_empty() {
        if measures.is_some() {
            return;
        }
        ui.label(RichText::new(l.t(
            "Start recording, then refresh the visuals or use the report: each visual BIcraft evaluates is listed here.",
            "Démarrez l'enregistrement, puis actualisez les visuels ou utilisez le rapport : chaque visuel évalué par BIcraft s'affiche ici.",
        ))
        .color(t.text_dim));
        return;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(l.t("Name", "Nom")).strong().color(t.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(l.t("Duration (ms)", "Durée (ms)"))
                    .strong()
                    .color(t.text),
            );
        });
    });
    egui::ScrollArea::vertical()
        .id_salt("bicraft-perf-rows")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // the latest first, as in Desktop
            for e in events.iter().rev() {
                row(app, ui, e, &t);
            }
        });
}

/// The measures timed, the slowest first: each unrolls to what it would gain by being written otherwise.
fn measures_timed(ui: &mut Ui, v: &Value, l: Lang, t: &Tokens) {
    ui.label(
        RichText::new(l.t("Measures, the slowest first", "Mesures, la plus lente d'abord"))
            .strong()
            .color(t.text),
    );
    let list = |v: &Value, k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
    let measures = list(v, "measures");
    if measures.is_empty() {
        ui.label(
            RichText::new(l.t("The model has no measure", "Le modèle n'a pas de mesure")).color(t.text_dim),
        );
    }
    egui::ScrollArea::vertical()
        .id_salt("bicraft-perf-measures")
        .max_height(ui.available_height() * 0.5)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for m in &measures {
                let text = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or_default();
                let took = m.get("evaluation_ms").and_then(Value::as_f64).unwrap_or(0.0);
                let advice = list(m, "advice");
                // what has something to say is marked by a word too
                let mark = match advice.is_empty() {
                    true => String::new(),
                    false => format!(" · {}", l.t("can be faster", "peut aller plus vite")),
                };
                let head = format!("{}  {} ms{mark}", clip(text("measure"), 60), ms_text(took, l));
                egui::CollapsingHeader::new(RichText::new(head).color(t.text))
                    .id_salt(("bicraft-perf-measure", text("table"), text("measure")))
                    .show(ui, |ui| measure_details(ui, m, &advice, l, t));
            }
            if let Some(n) = v.get("not_evaluated").and_then(Value::as_u64).filter(|n| *n > 0) {
                ui.label(
                    RichText::new(crate::trn!(
                        l,
                        n,
                        [
                            "{n} measure was not reached in time",
                            "{n} measures were not reached in time"
                        ],
                        [
                            "{n} mesure n'a pas été atteinte à temps",
                            "{n} mesures n'ont pas été atteintes à temps"
                        ]
                    ))
                    .color(t.text_dim),
                );
            }
        });
    ui.separator();
}

fn measure_details(ui: &mut Ui, m: &Value, advice: &[Value], l: Lang, t: &Tokens) {
    if let Some(why) = m.get("reason").and_then(Value::as_str) {
        ui.label(
            RichText::new(format!("⚠ {}", clip(&crate::engine_words::said(l, why), 300))).color(t.err_text),
        );
    }
    if m.get("visuals").and_then(Value::as_u64) == Some(0) {
        ui.label(RichText::new(l.t("No visual shows it", "Aucun visuel ne l'affiche")).color(t.text_dim));
    }
    if advice.is_empty() {
        ui.label(
            RichText::new(l.t(
                "Nothing in its formula is known to be slow",
                "Rien dans sa formule n'est connu pour être lent",
            ))
            .color(t.text_dim),
        );
    }
    advice_lines(ui, advice, l, t);
}

/// Each piece of advice: why, what was found and what to write instead, which is copied.
fn advice_lines(ui: &mut Ui, advice: &[Value], l: Lang, t: &Tokens) {
    for a in advice {
        let text = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default();
        ui.label(RichText::new(crate::engine_words::said(l, text("message"))).color(t.text));
        ui.label(
            RichText::new(format!(
                "[{}] {}",
                clip(text("measure"), 60),
                clip(text("found"), 300)
            ))
            .monospace()
            .color(t.text_dim),
        );
        if let Some(instead) = a.get("instead").and_then(Value::as_str) {
            ui.label(
                RichText::new(format!("→ {}", clip(instead, 300)))
                    .monospace()
                    .color(t.text),
            );
            if ui
                .button(l.t("Copy what to write instead", "Copier ce qu'il faut écrire"))
                .clicked()
            {
                ui.ctx().copy_text(instead.to_string());
            }
        }
    }
}

/// One visual's row: its name and total, unrolled to its parts and Copy query.
fn row(app: &mut App, ui: &mut Ui, e: &Value, t: &Tokens) {
    let l = app.lang;
    let Some(seq) = e.get("seq").and_then(Value::as_u64) else {
        return;
    };
    let name = row_name(app, e);
    let num = |k: &str| e.get(k).and_then(Value::as_f64);
    let total = num("total_ms").unwrap_or(0.0);
    let open = app.cmd.perf.expanded.contains(&seq);
    let label = clip(&name, 80);
    let mut toggle = false;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 22.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.label(RichText::new(ms_text(total, l)).color(t.text));
            ui.add_space(6.0);
            // the name takes what is left, cut at its edge; a chevron says unrolled or not
            let w = ui.available_width().max(40.0);
            let (rect, r) = ui.allocate_exact_size(egui::vec2(w, 22.0), egui::Sense::click());
            let painter = ui.painter_at(rect);
            if r.hovered() {
                painter.rect_filled(rect, egui::CornerRadius::same(4), t.hover);
            }
            let icon = if open {
                Icon::ChevronDown
            } else {
                Icon::ChevronRight
            };
            let at = egui::Rect::from_center_size(
                egui::pos2(rect.min.x + 8.0, rect.center().y),
                egui::vec2(12.0, 12.0),
            );
            crate::icons::paint(&painter, at, icon, t.text_dim, false);
            painter.text(
                egui::pos2(rect.min.x + 18.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                &label,
                egui::TextStyle::Body.resolve(ui.style()),
                t.text,
            );
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, &label));
            toggle = r
                .on_hover_text(l.t("Show the details", "Afficher le détail"))
                .clicked();
        },
    );
    if toggle {
        if open {
            app.cmd.perf.expanded.remove(&seq);
        } else {
            app.cmd.perf.expanded.insert(seq);
        }
    }
    if !open {
        return;
    }
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 16,
            right: 0,
            top: 0,
            bottom: 4,
        })
        .stroke(Stroke::NONE)
        .show(ui, |ui| {
            let line = |ui: &mut Ui, k: &str, v: String| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(k).color(t.text_dim));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(v).color(t.text));
                    });
                });
            };
            line(
                ui,
                l.t("Evaluation", "Évaluation"),
                num("evaluation_ms").map_or_else(|| "—".into(), |x| ms_text(x, l)),
            );
            line(
                ui,
                l.t("Render", "Rendu"),
                num("render_ms").map_or_else(|| l.t("not measured", "non mesuré").into(), |x| ms_text(x, l)),
            );
            if let Some(rows) = e.get("rows").and_then(Value::as_u64) {
                line(ui, l.t("Rows", "Lignes"), rows.to_string());
            }
            let cause = match e.get("cause").and_then(Value::as_str) {
                Some("refresh") => l.t("Refresh visuals", "Actualiser les visuels"),
                Some("highlight") => l.t("Highlighted part", "Partie mise en évidence"),
                Some("window") => l.t(
                    "Rows read past the first ones",
                    "Lignes lues au-delà des premières",
                ),
                _ => l.t("Report view", "Vue rapport"),
            };
            line(ui, l.t("Cause", "Origine"), cause.into());
            if let Some(st) = e.get("status").and_then(Value::as_str).filter(|s| *s != "ok") {
                let why = e.get("reason").and_then(Value::as_str).unwrap_or_default();
                ui.label(RichText::new(format!("⚠ {st}: {}", clip(why, 300))).color(t.err_text));
            }
            match e.get("query").and_then(Value::as_str) {
                Some(q) => {
                    if ui
                        .button(l.t("Copy query", "Copier la requête"))
                        .on_hover_text(l.t(
                            "The DAX query BIcraft evaluates for this visual",
                            "La requête DAX que BIcraft évalue pour ce visuel",
                        ))
                        .clicked()
                    {
                        ui.ctx().copy_text(q.to_string());
                        app.status = l.t("Query copied", "Requête copiée").to_string();
                    }
                }
                None => {
                    ui.label(
                        RichText::new(l.t("No query text", "Pas de texte de requête")).color(t.text_dim),
                    );
                }
            }
            for n in e
                .get("query_notes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                ui.label(
                    RichText::new(format!("· {}", clip(n, 300)))
                        .small()
                        .color(t.text_dim),
                );
            }
            let advice = e
                .get("advice")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            advice_lines(ui, &advice, l, t);
            // where the evaluation spent its time: BIcraft's column-store requests and the rest
            if let Some(d) = e.get("detail").filter(|d| d.is_object()) {
                egui::CollapsingHeader::new(l.t("Query detail", "Détail de la requête"))
                    .id_salt(("bicraft-perf-detail", seq))
                    .show(ui, |ui| crate::query_detail::show(ui, t, l, d, ("perf", seq)));
            }
        });
}
