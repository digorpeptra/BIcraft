//! The Problems pane (G209): the findings of `model.analyze` on the open document, kept up to date
//! while the pane is open. After each edit (a new snapshot revision) it waits for the edits to
//! settle ([`DEBOUNCE`]), then sends `model.analyze` to the document's source, which answers on its
//! own worker, so the window never waits for it. It runs BIcraft's model, Power Query and report
//! rules; the best-practice rules join them behind a toggle.
//!
//! The findings are listed errors first, each with its severity (icon and word), its message and
//! where it is; a click selects its object: a visual or a page on the canvas, a table, column,
//! measure or relationship in the Model view, a query in the Power Query editor. The status bar
//! shows the count, and a click on it opens the pane.
//! Role: validate model report (ui)

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::{Tab as View, Then, clip};
use crate::i18n::Lang;
use crate::icons::Icon;
use crate::model_view::Sel;
use crate::theme::Tokens;
use crate::widgets;

/// Seconds without a new edit before the checks run again.
pub const DEBOUNCE: f64 = 0.8;
/// Findings asked for and listed.
const MAX_FINDINGS: usize = 1000;

/// The pane's state, per document.
#[derive(Debug, Default)]
pub struct ProblemsUi {
    /// The pane is shown (the checks run only then).
    pub open: bool,
    /// The best-practice rules run too.
    pub best_practices: bool,
    /// The findings of the last analysis, errors first.
    pub findings: Vec<Value>,
    /// Findings left out past [`MAX_FINDINGS`].
    pub omitted: u64,
    /// Why the last analysis failed.
    pub error: Option<String>,
    /// The (revision, best practices) of the findings shown.
    pub analysed: Option<(u64, bool)>,
    /// The analysis in flight.
    asked: Option<(u64, bool)>,
    /// The revision last seen and when it was first seen (the debounce).
    seen: Option<(u64, f64)>,
}

impl ProblemsUi {
    /// Whether an analysis is on its way.
    pub fn busy(&self) -> bool {
        self.asked.is_some()
    }
}

/// The snapshot's revision (moves with every edit).
fn revision(app: &App) -> Option<u64> {
    app.loaded.as_ref()?.snap.get("revision")?.as_u64()
}

/// Opens or closes the pane.
pub fn toggle(app: &mut App) {
    app.cmd.problems.open = !app.cmd.problems.open;
}

/// Runs the checks when the document changed and the edits settled (called every frame).
pub fn tick(app: &mut App, ctx: &egui::Context) {
    if !app.cmd.problems.open || !app.has_doc() {
        return;
    }
    let Some(rev) = revision(app) else { return };
    let bpa = app.cmd.problems.best_practices;
    let want = (rev, bpa);
    let p = &mut app.cmd.problems;
    if p.analysed == Some(want) || p.asked == Some(want) || p.asked.is_some() {
        return;
    }
    let now = ctx.input(|i| i.time);
    // the first analysis, and a toggle of the rules, run at once; an edit waits for the next ones
    let settled = match p.seen {
        Some((r, at)) if r == rev => p.analysed.is_none_or(|(r, _)| r == rev) || now - at >= DEBOUNCE,
        _ => {
            p.seen = Some((rev, now));
            p.analysed.is_none_or(|(r, _)| r == rev)
        }
    };
    if !settled {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(DEBOUNCE));
        return;
    }
    if crate::ribbon::state(app, "model.analyze").is_err() {
        return;
    }
    let params = json!({"default_rules": bpa, "max_findings": MAX_FINDINGS});
    if app.run(
        Call {
            id: "model.analyze",
            params,
        },
        Then::Problems(rev, bpa),
    ) {
        app.cmd.problems.asked = Some(want);
    }
}

/// Severity rank: errors first.
fn rank(f: &Value) -> u8 {
    match f.get("severity").and_then(Value::as_str) {
        Some("error") => 0,
        Some("warning") => 1,
        _ => 2,
    }
}

/// The answer of an analysis asked at `rev`.
pub fn answer(app: &mut App, rev: u64, bpa: bool, r: Result<Value, String>) {
    let p = &mut app.cmd.problems;
    p.asked = None;
    match r {
        Ok(v) => {
            let mut found: Vec<Value> = v
                .get("findings")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            found.sort_by_key(rank);
            p.findings = found;
            p.omitted = v.get("findings_omitted").and_then(Value::as_u64).unwrap_or(0);
            p.error = None;
            p.analysed = Some((rev, bpa));
        }
        Err(e) => {
            p.error = Some(e);
            p.analysed = Some((rev, bpa));
        }
    }
}

/// Counts of (errors, warnings, info) among the findings.
pub fn counts(p: &ProblemsUi) -> (usize, usize, usize) {
    p.findings.iter().fold((0, 0, 0), |(e, w, i), f| match rank(f) {
        0 => (e + 1, w, i),
        1 => (e, w + 1, i),
        _ => (e, w, i + 1),
    })
}

/// The status bar's text: the count of the findings shown, or the pane's name before the first
/// analysis.
pub fn status_text(app: &App) -> String {
    let l = app.lang;
    let p = &app.cmd.problems;
    if p.analysed.is_none() {
        return l.t("Problems", "Problèmes").to_string();
    }
    let (e, w, i) = counts(p);
    crate::tr!(
        l,
        "✖ {error} errors  ⚠ {w} warnings  ℹ {i} info",
        "✖ {error} erreurs  ⚠ {w} avertissements  ℹ {i} info",
        error = e,
        w,
        i
    )
}

/// Where a finding is, in words.
fn where_text(l: Lang, f: &Value) -> String {
    let loc = f.get("location");
    let s = |k: &str| loc.and_then(|x| x.get(k)).and_then(Value::as_str);
    let mut parts = Vec::new();
    if let Some(p) = s("page") {
        parts.push(crate::tr!(l, "Page {p}", "Page {p}", p));
    }
    if let Some(v) = s("visual") {
        parts.push(crate::tr!(l, "visual {v}", "visuel {v}", v));
    }
    if let Some(q) = s("query") {
        parts.push(crate::tr!(l, "Query {q}", "Requête {q}", q));
    }
    if parts.is_empty()
        && let Some(o) = f.get("object").and_then(Value::as_str)
    {
        let kind = f.get("object_type").and_then(Value::as_str).unwrap_or_default();
        parts.push(format!("{kind} {o}"));
    }
    parts.join(", ")
}

/// The pane, when it is open.
pub fn show(app: &mut App, ui: &mut Ui, frame: egui::Frame) {
    tick(app, ui.ctx());
    if !app.cmd.problems.open {
        return;
    }
    egui::Panel::right("bicraft-problems-pane")
        .resizable(true)
        .default_size(320.0)
        .size_range(*crate::prefs::PANE_WIDTHS.start()..=*crate::prefs::PANE_WIDTHS.end())
        .frame(frame)
        .show(ui, |ui| pane(app, ui));
}

fn pane(app: &mut App, ui: &mut Ui) {
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(l.t("Problems", "Problèmes"))
                .font(crate::theme::bold(16.0))
                .color(t.text),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let tip = l.t("Close the Problems pane", "Fermer le volet Problèmes");
            if widgets::icon_toggle(ui, Icon::Close, tip, true, false).clicked() {
                app.cmd.problems.open = false;
            }
        });
    });
    let mut bpa = app.cmd.problems.best_practices;
    if ui
        .checkbox(
            &mut bpa,
            l.t(
                "Include best-practice rules",
                "Inclure les règles de bonnes pratiques",
            ),
        )
        .changed()
    {
        app.cmd.problems.best_practices = bpa;
    }
    let p = &app.cmd.problems;
    ui.horizontal(|ui| {
        let summary = ui.label(RichText::new(status_text(app)).color(t.text));
        crate::keyboard::live_region(ui.ctx(), summary.id, &status_text(app));
        if p.busy() {
            ui.spinner();
            ui.label(RichText::new(l.t("Checking…", "Vérification…")).color(t.text_dim));
        }
    });
    if let Some(e) = &p.error {
        ui.label(RichText::new(format!("✕ {}", clip(e, 300))).color(t.err));
    }
    if p.analysed.is_some() && p.findings.is_empty() && p.error.is_none() {
        ui.label(RichText::new(l.t("✓ No problem found", "✓ Aucun problème trouvé")).color(t.ok));
    }
    if p.omitted > 0 {
        ui.label(
            RichText::new(crate::trn!(
                l,
                p.omitted,
                ["{n} more not listed", "{n} more not listed"],
                ["{n} autre non listé", "{n} autres non listés"]
            ))
            .color(t.text_dim),
        );
    }
    ui.separator();
    let mut picked: Option<usize> = None;
    egui::ScrollArea::vertical()
        .id_salt("problems-list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for (i, f) in app.cmd.problems.findings.iter().enumerate() {
                let (mark, word, color) = match rank(f) {
                    0 => ("✖", l.t("Error", "Erreur"), t.err),
                    1 => ("⚠", l.t("Warning", "Avertissement"), t.warn),
                    _ => ("ℹ", l.t("Info", "Info"), t.text_dim),
                };
                let message = f
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_else(|| f.get("rule_name").and_then(Value::as_str).unwrap_or_default());
                let place = where_text(l, f);
                let mut text = egui::text::LayoutJob::default();
                let font = crate::theme::font(13.0);
                let add = |job: &mut egui::text::LayoutJob, s: &str, c: egui::Color32| {
                    job.append(
                        s,
                        0.0,
                        egui::TextFormat {
                            font_id: font.clone(),
                            color: c,
                            ..Default::default()
                        },
                    );
                };

                add(
                    &mut text,
                    &crate::tr!(l, "{mark} {word}: ", "{mark} {word} : ", mark, word),
                    color,
                );
                add(&mut text, &clip(message, 400), t.text);
                if !place.is_empty() {
                    add(&mut text, &format!("\n{place}"), t.text_dim);
                }
                text.wrap.max_width = ui.available_width();
                let r = ui.push_id(("problem", i), |ui| {
                    ui.add(egui::Button::selectable(false, text).wrap())
                        .on_hover_text(f.get("rule_id").and_then(Value::as_str).unwrap_or_default())
                });
                if r.inner.clicked() {
                    picked = Some(i);
                }
            }
        });
    if let Some(f) = picked.and_then(|i| app.cmd.problems.findings.get(i).cloned()) {
        go(app, &f);
    }
}

/// The text inside the last `[...]` of a DAX-style object name (`'Sales'[Amount]` → `Amount`).
fn member(object: &str) -> Option<String> {
    let open = object.rfind('[')?;
    let inner = object.get(open.saturating_add(1)..)?.strip_suffix(']')?;
    Some(inner.replace("]]", "]"))
}

/// Selects a finding's object.
pub fn go(app: &mut App, f: &Value) {
    let loc = f.get("location");
    let s = |k: &str| {
        loc.and_then(|x| x.get(k))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    if let Some(page) = s("page_name") {
        crate::analyze_ui::apply(
            app,
            crate::analyze_ui::Act::Go {
                page,
                visual: s("visual"),
            },
        );
        return;
    }
    if let Some(q) = s("query") {
        crate::pq_editor::open_on(app, Some(q));
        return;
    }
    let sel = model_sel(app, f);
    if let Some(sel) = sel {
        if app.tab != View::Model {
            app.show_tab(View::Model);
        }
        app.model_view.select(Some(sel));
    }
}

/// The Model view's selection a finding names.
fn model_sel(app: &App, f: &Value) -> Option<Sel> {
    let loc = f.get("location");
    let s = |k: &str| {
        loc.and_then(|x| x.get(k))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    if let Some(name) = s("relationship") {
        let rels = app
            .loaded
            .as_ref()?
            .snap
            .pointer("/model/relationships")?
            .as_array()?;
        if let Some(i) = rels
            .iter()
            .position(|r| r.get("name").and_then(Value::as_str) == Some(name.as_str()))
        {
            return Some(Sel::Rel(i));
        }
    }
    let table = s("table")
        .or_else(|| s("from_table"))
        .or_else(|| f.get("table").and_then(Value::as_str).map(str::to_string))?;
    if let Some(name) = s("column") {
        return Some(Sel::Column { table, name });
    }
    if let Some(name) = s("measure") {
        return Some(Sel::Measure { table, name });
    }
    let object = f.get("object").and_then(Value::as_str).unwrap_or_default();
    match f.get("object_type").and_then(Value::as_str) {
        Some("Column" | "CalculatedColumn" | "DataColumn") => {
            member(object).map(|name| Sel::Column { table, name })
        }
        Some("Measure") => member(object).map(|name| Sel::Measure { table, name }),
        _ => Some(Sel::Table(table)),
    }
}
