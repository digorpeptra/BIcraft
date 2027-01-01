//! What a cancelled command leaves, shared by `crates/engine/examples/cancel_bench.rs` (how long it takes to
//! end) and `crates/engine/tests/files/cancelled_tests.rs` (cancelled at drawn moments).
//!
//! Not a crate: included with a `#[path]` attribute, as `tempdir.rs` is.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::hash::{Hash as _, Hasher as _};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bicraft_engine::Session;
use serde_json::{Value, json};

/// The commands cancelled: what each is, and the file it opens.
pub const KINDS: &[&str] = &[
    "refresh a project",
    "refresh a pbix",
    "refresh, slow steps",
    "save a pbix",
    "save a project",
    "save as a new pbix",
    "save as a new project",
    "save a project as another",
    "render the pages",
    "export to PDF",
    "export data to Excel",
    "export data to CSV",
];

fn run(s: &mut Session, id: &str, p: Value) -> Result<Value, String> {
    s.execute(id, &p).map_err(|e| format!("{id}: {e}"))
}

/// The files the commands work on, in `dir`: a table of `rows` rows read from CSV with a calculated column, a
/// table whose rows take a function each, and a report of `pages` pages; as a project and as a `.pbix`.
pub fn make(dir: &Path, rows: usize, pages: usize) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    let mut csv = std::io::BufWriter::new(std::fs::File::create(dir.join("sales.csv")).map_err(io)?);
    writeln!(csv, "Id,Day,Product,Customer,Amount").map_err(io)?;
    for i in 0..rows {
        let (h, day) = (i.wrapping_mul(2_654_435_761) % 1_000_003, i % 28 + 1);
        writeln!(
            csv,
            "{i},2025-{:02}-{day:02},Product {},Customer {h},{}.{:02}",
            i / 28 % 12 + 1,
            h % 97,
            h % 5000,
            i % 100
        )
        .map_err(io)?;
    }
    csv.into_inner()
        .map_err(|e| e.to_string())?
        .sync_all()
        .map_err(io)?;
    let sales = "let Source = Csv.Document(File.Contents(\"sales.csv\"), [Delimiter=\",\", Encoding=65001]), \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
         Typed = Table.TransformColumnTypes(Promoted, {{\"Id\", Int64.Type}, {\"Day\", type date}, \
         {\"Product\", type text}, {\"Customer\", type text}, {\"Amount\", type number}}) in Typed";
    let slow = format!(
        "let Rows = Table.FromList(List.Numbers(1, {}), Splitter.SplitByNothing(), {{\"N\"}}), \
         Typed = Table.TransformColumnTypes(Rows, {{{{\"N\", Int64.Type}}}}), \
         Text = Table.AddColumn(Typed, \"T\", each Text.Combine(List.Transform({{1..8}}, (k) => \
         Text.From(Number.Mod([N] * k, 1009)))), type text), Sorted = Table.Sort(Text, {{\"T\"}}) in Sorted",
        rows / 4 + 1
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}))?;
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": sales, "data_root": dir}),
    )?;
    run(&mut s, "table.import", json!({"name": "Slow", "m": slow}))?;
    run(
        &mut s,
        "column.add",
        json!({"table": "Sales", "name": "Twice", "expression": "Sales[Amount] * 2"}),
    )?;
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    )?;
    let names: Vec<String> = (0..pages).map(|p| format!("Page {p}")).collect();
    run(&mut s, "report.new", json!({"pages": names}))?;
    run(
        &mut s,
        "report.settings",
        json!({"export_data": "AllowSummarizedAndUnderlying"}),
    )?;
    for name in &names {
        for v in 0..12 {
            let (kind, fields) = match v % 4 {
                0 => (
                    "tableEx",
                    json!([{"role": "Values", "field": "Sales[Customer]"}, {"role": "Values", "field": "[Total]"}]),
                ),
                1 => (
                    "clusteredColumnChart",
                    json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
                ),
                2 => (
                    "lineChart",
                    json!([{"role": "Category", "field": "Sales[Day]"}, {"role": "Y", "field": "[Total]"}]),
                ),
                _ => ("card", json!([{"role": "Values", "field": "[Total]"}])),
            };
            run(
                &mut s,
                "visual.add",
                json!({"page": name, "visual_type": kind, "x": v % 4 * 320, "y": v / 4 * 240, "width": 310,
                    "height": 230, "fields": fields}),
            )?;
        }
    }
    let pbix = dir.join("shop.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix, "data_root": dir}))?;
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": pbix, "data_root": dir}))?;
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.join("project").join("Shop.pbip")}),
    )?;
    run(&mut s, "model.refresh", json!({"data_root": dir}))?;
    Ok(())
}

/// A session with the file that the command `kind` works on, edited so that there is something to do.
pub fn open(kind: &str, dir: &Path) -> Result<Session, String> {
    let project = matches!(
        kind,
        "refresh a project"
            | "refresh, slow steps"
            | "save a project"
            | "save as a new pbix"
            | "save a project as another"
    );
    let file = match project {
        true => dir.join("project").join("Shop.pbip"),
        false => dir.join("shop.pbix"),
    };
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": file, "data_root": dir}))?;
    if kind.starts_with("save") {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": "Triple", "expression": "Sales[Amount] * 3"}),
        )?;
        run(
            &mut s,
            "table.import",
            json!({"name": "Extra", "dax": "SELECTCOLUMNS(Sales, \"C\", Sales[Customer])"}),
        )?;
    }
    Ok(s)
}

/// The command `kind` itself, over the files of `dir`.
pub fn command(kind: &str, dir: &Path) -> (&'static str, Value) {
    let out = dir.join("out");
    match kind {
        "refresh a project" => (
            "model.refresh",
            json!({"tables": ["Sales"], "full": true, "data_root": dir}),
        ),
        "refresh a pbix" => ("model.refresh", json!({"full": true, "data_root": dir})),
        "refresh, slow steps" => (
            "model.refresh",
            json!({"tables": ["Slow"], "full": true, "data_root": dir}),
        ),
        "save a pbix" | "save a project" => ("file.save", json!({"data_root": dir})),
        "save as a new pbix" => (
            "file.save_as",
            json!({"path": dir.join("new.pbix"), "data_root": dir}),
        ),
        "save as a new project" | "save a project as another" => {
            ("file.save_as", json!({"path": dir.join("new").join("New.pbip")}))
        }
        "render the pages" => ("report.render", json!({"out": out, "scale": 2})),
        "export to PDF" => ("report.export_pdf", json!({"out": dir.join("out.pdf")})),
        "export data to CSV" => ("visual.export_data", json!({"out": dir.join("out.csv")})),
        _ => ("visual.export_data", json!({"out": dir.join("out.xlsx")})),
    }
}

/// [`command`] with the name of a visual of `s` where it takes one.
pub fn command_on(s: &Session, kind: &str, dir: &Path) -> Result<(&'static str, Value), String> {
    let (id, mut p) = command(kind, dir);
    if id == "visual.export_data" {
        let page = s.report.as_ref().and_then(|r| r.pages.first());
        // (the days of a line, with each of the rows behind them)
        let of = match kind {
            "export data to CSV" => "lineChart",
            _ => "tableEx",
        };
        let visual = page.and_then(|p| p.visuals.iter().find(|v| v.visual_type.as_deref() == Some(of)));
        p["visual"] = json!(visual.ok_or("no such visual")?.name);
        p["page"] = json!("Page 0");
        p["kind"] = json!("underlying");
    }
    Ok((id, p))
}

/// Every file and folder of `dir`, with what it holds.
pub fn files(dir: &Path) -> BTreeMap<PathBuf, (u64, u64)> {
    let mut all = BTreeMap::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(d) = folders.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                all.insert(p.clone(), (0, 0));
                folders.push(p);
            } else {
                let bytes = std::fs::read(&p).unwrap_or_default();
                let mut h = std::hash::DefaultHasher::new();
                bytes.hash(&mut h);
                all.insert(p, (bytes.len() as u64, h.finish()));
            }
        }
    }
    all
}

/// What differs between two readings of the files.
pub fn changed(before: &BTreeMap<PathBuf, (u64, u64)>, after: &BTreeMap<PathBuf, (u64, u64)>) -> Vec<String> {
    let name = |p: &Path| {
        p.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let mut out: Vec<String> = Vec::new();
    for (p, v) in before {
        match after.get(p) {
            None => out.push(format!("{} is gone", name(p))),
            Some(now) if now != v => out.push(format!("{} changed", name(p))),
            Some(_) => {}
        }
    }
    let new = after.keys().filter(|p| !before.contains_key(*p));
    out.extend(new.map(|p| format!("{} is new", name(p))));
    out
}

/// What the session holds: its model, its report, what may be undone, and figures of its rows.
pub fn state(s: &mut Session) -> Result<Vec<(&'static str, String)>, String> {
    let asked = "EVALUATE ROW(\"rows\", COUNTROWS(Sales), \"sum\", SUM(Sales[Amount]), \"names\", DISTINCTCOUNT(Sales[Customer]), \"slow\", COUNTROWS(Slow))";
    let rows = run(s, "dax.evaluate", json!({"query": asked}))?;
    Ok(vec![
        ("the model", format!("{:?}", s.model)),
        ("the report", format!("{:?}", s.report)),
        ("unsaved", format!("{} {}", s.dirty, s.report_dirty)),
        ("undo", run(s, "edit.history", json!({}))?.to_string()),
        ("the rows", rows["rows"].to_string()),
    ])
}

/// One command cancelled.
pub struct Ended {
    /// From the cancellation to the end of the command; `None`: it had ended before.
    pub after: Option<Duration>,
    pub result: Result<Value, String>,
}

/// Runs `id` on `s`, cancelled `at` after it began.
pub fn cancelled_at(s: &mut Session, id: &str, p: &Value, at: Duration) -> Ended {
    let flag = Arc::new(AtomicBool::new(false));
    let over = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        let (raised, done) = (Arc::clone(&flag), Arc::clone(&over));
        let watch = scope.spawn(move || {
            let begun = Instant::now();
            while begun.elapsed() < at {
                if done.load(Ordering::SeqCst) {
                    return None;
                }
                std::thread::sleep(at.saturating_sub(begun.elapsed()).min(Duration::from_millis(5)));
            }
            raised.store(true, Ordering::SeqCst);
            Some(Instant::now())
        });
        let result = s.execute_with_cancel(id, p, Some(flag));
        let end = Instant::now();
        over.store(true, Ordering::SeqCst);
        let after = watch
            .join()
            .ok()
            .flatten()
            .and_then(|t| end.checked_duration_since(t));
        Ended { after, result }
    })
}

/// `from` with all it holds, at `to`.
pub fn copy(from: &Path, to: &Path) -> Result<(), String> {
    let io = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(to).map_err(io)?;
    for e in std::fs::read_dir(from).map_err(io)?.flatten() {
        let at = to.join(e.file_name());
        match e.path().is_dir() {
            true => copy(&e.path(), &at)?,
            false => std::fs::copy(e.path(), at).map(|_| ()).map_err(io)?,
        }
    }
    Ok(())
}

/// A session with a copy of the files of `made` in `work`, and what there was before the command `kind`.
pub struct Start {
    pub session: Session,
    pub held: Vec<(&'static str, String)>,
    pub files: BTreeMap<PathBuf, (u64, u64)>,
    pub command: (&'static str, Value),
}

pub fn start(kind: &str, made: &Path, work: &Path) -> Result<Start, String> {
    let _ = std::fs::remove_dir_all(work);
    copy(made, work)?;
    let mut session = open(kind, work)?;
    Ok(Start {
        held: state(&mut session)?,
        files: files(work),
        command: command_on(&session, kind, work)?,
        session,
    })
}

impl Start {
    /// Runs the command, cancelled `at` after it began, and says what differs from before where it was stopped.
    pub fn cancelled(&mut self, at: Duration, work: &Path) -> Result<(Ended, Vec<String>), String> {
        let (id, p) = &self.command;
        let e = cancelled_at(&mut self.session, id, p, at);
        let mut left = Vec::new();
        if let Err(why) = &e.result {
            left = changed(&self.files, &files(work));
            let now = state(&mut self.session)?;
            let differs = self.held.iter().zip(&now).filter(|(a, b)| a != b);
            left.extend(differs.map(|(a, _)| format!("{} differs", a.0)));
            if !why.contains("cancelled by the client") {
                left.push(why.chars().take(300).collect());
            }
        }
        Ok((e, left))
    }
}

/// What came of the command `kind` cancelled at moments drawn from `seed`.
#[derive(Debug, Default)]
pub struct Drawn {
    /// Stopped, and done before it heard.
    pub stopped: usize,
    pub done: usize,
    /// The longest it went on after the cancellation.
    pub longest: Duration,
    /// What a stopped one left, with its number.
    pub left: Vec<String>,
}

/// Cancels the command `kind` at `times` moments of the time it takes, drawn from `seed`, over the files of
/// `made`. A stopped one is run again on the same session: what it left would show there. The last one runs whole.
pub fn drawn(kind: &str, made: &Path, work: &Path, seed: u64, times: usize) -> Result<Drawn, String> {
    let mut s = start(kind, made, work)?;
    let whole = Instant::now();
    let (id, p) = &s.command;
    run(&mut s.session, id, p.clone()).map_err(|e| format!("{kind}: {e}"))?;
    let whole = whole.elapsed();
    let mut out = Drawn::default();
    let mut x = seed ^ 0x9e37_79b9_7f4a_7c15;
    let mut fresh = false;
    for n in 0..times {
        if !fresh {
            s = start(kind, made, work)?;
        }
        // (xorshift64)
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let at = whole.mul_f64((x % 10_000) as f64 / 10_000.0);
        let (e, left) = s.cancelled(at, work)?;
        fresh = e.result.is_err() && left.is_empty();
        match e.result {
            Ok(_) => out.done += 1,
            Err(_) => out.stopped += 1,
        }
        out.longest = out.longest.max(e.after.unwrap_or_default());
        out.left.extend(
            left.into_iter()
                .map(|l| format!("{kind}, seed {seed}, moment {n} at {at:?}: {l}")),
        );
    }
    if fresh {
        let (id, p) = &s.command;
        run(&mut s.session, id, p.clone()).map_err(|e| format!("{kind}, whole after the others: {e}"))?;
    }
    Ok(out)
}
