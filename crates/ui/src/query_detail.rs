//! Query detail (docs/gaps.md G149): where one query spent its time, as BIcraft measures its own
//! engine (`dax.evaluate {detail: true}`, and each event of the Performance analyzer). A bar
//! splits the total between BIcraft's column-store requests and the rest of its evaluation, with
//! the numbers in words beside it (and in the bar's accessible name), then a summary line and
//! the table of requests: kind, table, columns, filters pushed into it, rows scanned and
//! returned, time and whether a cache answered it.
//!
//! Role: describe query vertipaq (ui)
//!
//! Only the view is the UI's; the detail is the engine's. The times are BIcraft's own and are
//! never compared with another product's.

use std::hash::Hash;

use egui::{RichText, Sense, Ui, vec2};
use serde_json::Value;

use crate::answer;
use crate::app::clip;
use crate::i18n::Lang;
use crate::perf_pane::ms_text;
use crate::theme::Tokens;

/// Requests listed (the engine keeps more; the rest is counted).
const MAX_ROWS: usize = 500;
/// Longest cell text, in characters (the whole text shows on hover).
const MAX_CELL: usize = 80;
/// Height of the timeline bar.
const BAR_H: f32 = 14.0;

fn num(v: &Value, k: &str) -> f64 {
    v.get(k)
        .and_then(Value::as_f64)
        .filter(|x| x.is_finite())
        .unwrap_or(0.0)
}

fn int(v: &Value, k: &str) -> usize {
    v.get(k)
        .and_then(Value::as_u64)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
}

fn percent(part: f64, total: f64) -> f64 {
    if total > 0.0 {
        (part / total * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// The bar's numbers in words (its accessible name too).
pub fn timeline_text(d: &Value, l: Lang) -> String {
    let total = num(d, "total_ms");
    let storage = num(d, "storage_ms");
    let eval = num(d, "evaluation_ms");
    let (ps, pe) = (percent(storage, total), percent(eval, total));
    crate::tr!(
        l,
        "Column store {storage} ms ({ps} %), rest of the evaluation {eval} ms ({pe} %), total {total} ms",
        "Stockage en colonnes {storage} ms ({ps} %), reste de l'évaluation {eval} ms ({pe} %), total {total} ms",
        storage = ms_text(storage, l),
        ps = format!("{:.0}", ps),
        eval = ms_text(eval, l),
        pe = format!("{:.0}", pe),
        total = ms_text(total, l)
    )
}

/// The counts under the bar.
pub fn summary_text(d: &Value, l: Lang) -> String {
    let requests = answer::count(int(d, "storage_requests"), l);
    let hits = answer::count(int(d, "cache_hits"), l);
    let scanned = answer::count(int(d, "rows_scanned"), l);
    let made = answer::count(int(d, "rows_materialized"), l);
    crate::tr!(
        l,
        "{requests} column-store requests, {hits} answered from a cache, {scanned} rows scanned, {made} rows handed to the evaluation",
        "{requests} requêtes au stockage en colonnes, {hits} servies par un cache, {scanned} lignes parcourues, {made} lignes remises à l'évaluation",
        requests,
        hits,
        scanned,
        made
    )
}

/// How a chart over a continuous axis chose the points it draws (G212): from the column store's
/// codes, or from the evaluated rows and why; `None` for another visual.
pub fn continuous_axis_text(d: &Value, l: Lang) -> Option<String> {
    let a = d.get("continuous_axis")?;
    let why = a.get("reason").and_then(Value::as_str);
    Some(match (a.get("points_from").and_then(Value::as_str)?, why) {
        ("codes", _) => l
            .t(
                "Points drawn chosen from the column store's codes",
                "Points tracés choisis d'après les codes du stockage en colonnes",
            )
            .to_string(),
        (_, Some(r)) => crate::tr!(
            l,
            "Points drawn chosen from the evaluated rows: {r}",
            "Points tracés choisis d'après les lignes évaluées : {r}",
            r
        ),
        _ => l
            .t(
                "Points drawn chosen from the evaluated rows",
                "Points tracés choisis d'après les lignes évaluées",
            )
            .to_string(),
    })
}

/// A request's kind in words.
pub fn kind_text(r: &Value, l: Lang) -> String {
    let kind = r.get("kind").and_then(Value::as_str).unwrap_or_default();
    match kind {
        "aggregate" => {
            let f = r.get("function").and_then(Value::as_str).unwrap_or_default();
            crate::tr!(l, "Aggregate {f}", "Agrégat {f}", f)
        }
        "sums" => l.t("Several sums", "Plusieurs sommes").to_string(),
        "terms" => l.t("Sum of products", "Somme de produits").to_string(),
        "iterate" => l.t("Row iterator", "Itérateur de lignes").to_string(),
        "group" => l.t("Combinations", "Combinaisons").to_string(),
        "values" => l.t("Distinct values", "Valeurs distinctes").to_string(),
        "rows" => l.t("Visible rows", "Lignes visibles").to_string(),
        "all" => l.t("All values", "Toutes les valeurs").to_string(),
        "table" => l.t("Kept grouping", "Regroupement gardé").to_string(),
        other => other.to_string(),
    }
}

/// Where a request's answer came from, in words.
pub fn cache_text(r: &Value, l: Lang) -> &'static str {
    if r.get("answered").and_then(Value::as_bool) == Some(false) {
        return l.t("declined", "refusée");
    }
    match r.get("cache").and_then(Value::as_str).unwrap_or_default() {
        "hit" => l.t("cache hit", "servie par le cache"),
        "derived" => l.t("from a finer cached scan", "d'un parcours plus fin en cache"),
        "aggregation" => l.t("aggregation table", "table d'agrégation"),
        "miss" => l.t("scanned, kept", "parcourue, gardée"),
        _ => l.t("scanned", "parcourue"),
    }
}

fn list(r: &Value, k: &str) -> String {
    r.get(k)
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "))
        .unwrap_or_default()
}

/// A cell, cut with the whole text on hover.
fn cell(ui: &mut Ui, t: &Tokens, text: &str) {
    let shown = clip(text, MAX_CELL);
    let r = ui.label(RichText::new(&shown).color(t.text));
    if shown != text {
        r.on_hover_text(text);
    }
}

/// The timeline bar of the two parts, drawn with theme tokens; its name says the numbers.
fn bar(ui: &mut Ui, t: &Tokens, d: &Value, l: Lang) {
    let words = timeline_text(d, l);
    let total = num(d, "total_ms");
    let storage = num(d, "storage_ms");
    let w = ui.available_width().clamp(80.0, 640.0);
    let (rect, r) = ui.allocate_exact_size(vec2(w, BAR_H), Sense::focusable_noninteractive());
    let split = if total > 0.0 {
        rect.min.x + rect.width() * (storage / total).clamp(0.0, 1.0) as f32
    } else {
        rect.min.x
    };
    let p = ui.painter_at(rect);
    p.rect_filled(rect, egui::CornerRadius::same(3), t.warn);
    let left = egui::Rect::from_min_max(rect.min, egui::pos2(split, rect.max.y));
    p.rect_filled(left, egui::CornerRadius::same(3), t.accent);
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(3),
        egui::Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Figure, true, &words));
    // the legend: each part's colour beside its words (never colour alone)
    let legend = |ui: &mut Ui, color: egui::Color32, text: String| {
        ui.horizontal(|ui| {
            let (sq, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter().rect_filled(sq, egui::CornerRadius::same(2), color);
            ui.label(RichText::new(text).color(t.text));
        });
    };
    let (ps, pe) = (percent(storage, total), percent(num(d, "evaluation_ms"), total));
    legend(
        ui,
        t.accent,
        crate::tr!(
            l,
            "Column store: {storage} ms ({ps} %)",
            "Stockage en colonnes : {storage} ms ({ps} %)",
            storage = ms_text(storage, l),
            ps = format!("{:.0}", ps)
        ),
    );
    legend(
        ui,
        t.warn,
        crate::tr!(
            l,
            "Rest of the evaluation: {evaluation_ms} ms ({pe} %)",
            "Reste de l'évaluation : {evaluation_ms} ms ({pe} %)",
            evaluation_ms = ms_text(num(d, "evaluation_ms"), l),
            pe = format!("{:.0}", pe)
        ),
    );
}

/// Draws the query detail `d` (the engine's `detail` object).
pub fn show(ui: &mut Ui, t: &Tokens, l: Lang, d: &Value, salt: impl Hash + std::fmt::Debug) {
    ui.label(
        RichText::new(l.t("Query detail", "Détail de la requête"))
            .font(crate::theme::bold(14.0))
            .color(t.text),
    );
    ui.label(
        RichText::new(l.t(
            "BIcraft's own measurements of its own engine",
            "Mesures propres à BIcraft, sur son propre moteur",
        ))
        .small()
        .color(t.text_dim),
    );
    bar(ui, t, d, l);
    ui.label(RichText::new(summary_text(d, l)).color(t.text));
    if let Some(a) = continuous_axis_text(d, l) {
        ui.label(RichText::new(a).color(t.text));
    }
    let requests: Vec<&Value> = d
        .get("requests")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    if requests.is_empty() {
        ui.label(
            RichText::new(l.t(
                "No column-store request: the evaluation answered on its own.",
                "Aucune requête au stockage en colonnes : l'évaluation a répondu seule.",
            ))
            .color(t.text_dim),
        );
        return;
    }
    let more = int(d, "requests_dropped").saturating_add(requests.len().saturating_sub(MAX_ROWS));
    let id = egui::Id::unique(("bicraft-query-detail", salt));
    egui::ScrollArea::both()
        .id_salt(id)
        .max_height(260.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new(id.with("grid"))
                .striped(true)
                .num_columns(9)
                .spacing(vec2(12.0, 4.0))
                .show(ui, |ui| {
                    for h in [
                        l.t("#", "n°"),
                        l.t("Request", "Requête"),
                        l.t("Table", "Table"),
                        l.t("Columns", "Colonnes"),
                        l.t("Filters", "Filtres"),
                        l.t("Rows scanned", "Lignes parcourues"),
                        l.t("Rows returned", "Lignes renvoyées"),
                        l.t("Time (ms)", "Durée (ms)"),
                        l.t("Cache", "Cache"),
                    ] {
                        ui.label(RichText::new(h).strong().color(t.text));
                    }
                    ui.end_row();
                    for (i, r) in requests.iter().take(MAX_ROWS).enumerate() {
                        let level = int(r, "level").min(8);
                        // a request made inside another is indented, with a word for screen readers
                        let n = format!("{}{}", "  ".repeat(level), i.saturating_add(1));
                        cell(ui, t, &n);
                        let mut kind = kind_text(r, l);
                        if level > 0 {
                            kind = crate::tr!(
                                l,
                                "{kind} (inside the one above)",
                                "{kind} (dans la précédente)",
                                kind
                            );
                        }
                        cell(ui, t, &kind);
                        cell(ui, t, r.get("table").and_then(Value::as_str).unwrap_or_default());
                        let mut cols = list(r, "columns");
                        let by = list(r, "group_by");
                        if !by.is_empty() {
                            let sep = if cols.is_empty() { "" } else { "; " };
                            cols = crate::tr!(l, "{cols}{sep}by {by}", "{cols}{sep}par {by}", cols, sep, by);
                        }
                        cell(ui, t, &cols);
                        let filters = r
                            .get("filters")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("; "))
                            .unwrap_or_default();
                        cell(ui, t, if filters.is_empty() { "—" } else { &filters });
                        cell(ui, t, &answer::count(int(r, "rows_scanned"), l));
                        let returned = match r.get("rows_returned").and_then(Value::as_u64) {
                            Some(n) => answer::count(usize::try_from(n).unwrap_or(usize::MAX), l),
                            None => "—".into(),
                        };
                        cell(ui, t, &returned);
                        cell(ui, t, &ms_text(num(r, "ms"), l));
                        cell(ui, t, cache_text(r, l));
                        ui.end_row();
                    }
                });
        });
    if more > 0 {
        ui.label(
            RichText::new(crate::trn!(
                l,
                more,
                ["{n} more request not listed", "{n} more requests not listed"],
                ["{n} autre requête non listée", "{n} autres requêtes non listées"],
                n = answer::count(more, l)
            ))
            .color(t.text_dim),
        );
    }
}
