//! The acts of `cargo xtask bench everyday`, each part in a process of its own.
//! Role: measure report memory (cli)

use std::collections::HashMap;
use std::path::Path;
use std::time::Instant;

use bicraft_engine::{Session, SnapshotLimits};
use bicraft_render::{FontBook, RenderOptions, render_page};
use serde_json::{Value, json};

use super::{Act, note};
use crate::engine_bench::peak_rss;

/// The other pages of the report.
const PAGES: [&str; 3] = ["Products", "Stores", "Customers"];
const FIRST: &str = "Overview";
/// The formula of the author's edit: the sales of more than one item.
const FORMULA: &str = "CALCULATE(SUM(Ventes[Montant]), Ventes[Quantite] > 1)";
/// The states of a visual's data that a page may show and still be a measure.
const WITH_FIGURES: [&str; 3] = ["ok", "partial_blank", "not_bound"];

/// Does `part` once over the files of `dir`: what each act took.
pub fn part(part: &str, dir: &Path) -> Result<Vec<Act>, String> {
    let mut acts = Vec::new();
    let mut w = Window {
        session: Session::new(),
        // the window has its fonts before it opens a file
        fonts: FontBook::bundled_only(),
    };
    let report = dir.join(super::REPORT);
    let copy = dir.join(super::COPY);
    let memory = match part {
        "make" => {
            make(&mut w, dir, &report, &mut acts)?;
            "memory: making it"
        }
        "read" => {
            read(&mut w, &report, &mut acts)?;
            "memory: reading it"
        }
        "change" => {
            change(&mut w, dir, &copy, &mut acts)?;
            "memory: changing it"
        }
        "refresh" => {
            refresh(&mut w, dir, &copy, &mut acts)?;
            "memory: refreshing it"
        }
        _ => return Err(format!("no such part: {part}")),
    };
    if let Some(peak) = peak_rss(std::process::id()) {
        note(&mut acts, memory, "MB", peak as f64 / 1e6);
    }
    Ok(acts)
}

fn make(w: &mut Window, dir: &Path, report: &Path, acts: &mut Vec<Act>) -> Result<(), String> {
    let mut spent = 0.0;
    for c in crate::readers::report_over(dir, report)? {
        let id = c["command"].as_str().unwrap_or_default();
        spent += w.act(id, c["params"].clone())?.0;
    }
    note(acts, "make the report from CSV files, saved", "s", spent);
    let file = std::fs::metadata(report).map_err(|e| format!("{}: {e}", report.display()))?;
    note(acts, "its file", "MB", file.len() as f64 / 1e6);
    Ok(())
}

fn read(w: &mut Window, report: &Path, acts: &mut Vec<Act>) -> Result<(), String> {
    let open = w.act("file.open", json!({"path": report}))?.0 + w.shown(FIRST)?;
    note(acts, "open the report", "s", open);
    let mut slowest = 0.0_f64;
    for page in PAGES {
        slowest = slowest.max(w.turn(page)?);
    }
    note(acts, "turn to a new page, the slowest of three", "s", slowest);
    let slicer = w.slicer(FIRST, "Magasin[Region]")?;
    w.turn(FIRST)?;
    let mut slowest = 0.0_f64;
    for region in ["Region1", "Region2", "Region3"] {
        let click = w.act(
            "view.interact",
            json!({"action": "slicer_set", "page": FIRST, "visual": slicer, "values": [region]}),
        )?;
        slowest = slowest.max(click.0 + w.shown(FIRST)?);
    }
    note(acts, "click a slicer, the slowest of three", "s", slowest);
    Ok(())
}

fn change(w: &mut Window, dir: &Path, report: &Path, acts: &mut Vec<Act>) -> Result<(), String> {
    w.act("file.open", json!({"path": report}))?;
    w.shown(FIRST)?;
    let edit = w
        .act("measure.set", json!({"name": "CA", "expression": FORMULA}))?
        .0;
    note(acts, "change a formula", "s", edit + w.shown(FIRST)?);
    note(acts, "save", "s", w.act("file.save", json!({}))?.0);
    let out = dir.join("report.pdf");
    let (pdf, said) = w.act("report.export_pdf", json!({"out": out, "system_fonts": false}))?;
    if said["visuals_not_shown"].as_u64().unwrap_or(0) > 0 {
        return Err(format!("the PDF lacks figures: {}", said["warnings"]));
    }
    note(acts, "every page to PDF", "s", pdf);
    Ok(())
}

fn refresh(w: &mut Window, dir: &Path, report: &Path, acts: &mut Vec<Act>) -> Result<(), String> {
    w.act("file.open", json!({"path": report}))?;
    let (time, said) = w.act("model.refresh", json!({"full": true, "data_root": dir}))?;
    crate::bench::refreshed_rows(&said, "Ventes")?;
    note(acts, "refresh every table", "s", time);
    note(acts, "the page after a refresh", "s", w.shown(FIRST)?);
    Ok(())
}

/// What the app's window does with its session and its drawing, without the screen.
struct Window {
    session: Session,
    fonts: FontBook,
}

impl Window {
    /// Runs a command: its seconds, its answer.
    fn act(&mut self, id: &str, params: Value) -> Result<(f64, Value), String> {
        let t = Instant::now();
        let said = self
            .session
            .execute(id, &params)
            .map_err(|e| format!("{id}: {e}"))?;
        Ok((t.elapsed().as_secs_f64(), said))
    }

    fn turn(&mut self, page: &str) -> Result<f64, String> {
        let turn = self.act("view.interact", json!({"action": "page", "page": page}))?;
        Ok(turn.0 + self.shown(page)?)
    }

    /// The seconds until `page`, the one shown, is drawn with the figures of all its visuals; the
    /// other pages wait, as in the window.
    fn shown(&self, page: &str) -> Result<f64, String> {
        let t = Instant::now();
        let snap = self.session.snapshot_with(&SnapshotLimits {
            shown_page_only: true,
            validate: false,
            data_budget_ms: 600_000,
            ..SnapshotLimits::default()
        });
        let pages = snap["report"]["pages"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let (at, shown) = pages
            .iter()
            .enumerate()
            .find(|(_, p)| p["display_name"] == page)
            .ok_or_else(|| format!("no page {page}"))?;
        let options = RenderOptions {
            system_fonts: false,
            hits: true,
            raw: true,
            ..RenderOptions::default()
        };
        let none = HashMap::<String, Vec<u8>>::new();
        let drawn = render_page(&snap, at, &none, &self.fonts, &options).map_err(|e| e.to_string())?;
        std::hint::black_box(&drawn);
        let seconds = t.elapsed().as_secs_f64();
        super::with_figures(shown, &WITH_FIGURES).map_err(|e| format!("{page}: {e}"))?;
        Ok(seconds)
    }

    /// The name of the slicer of `page` over the column `field`.
    fn slicer(&mut self, page: &str, field: &str) -> Result<String, String> {
        let (_, said) = self.act("report.summary", json!({"page": page}))?;
        let over = |v: &Value| {
            let fields = v["fields"].as_array().map(Vec::as_slice).unwrap_or_default();
            v["visual_type"] == "slicer" && fields.iter().any(|f| f["field"] == field)
        };
        let visuals = said.pointer("/pages/0/visuals").and_then(Value::as_array);
        visuals
            .and_then(|l| l.iter().find(|v| over(v)))
            .and_then(|v| v["name"].as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("{page}: no slicer over {field}"))
    }
}
