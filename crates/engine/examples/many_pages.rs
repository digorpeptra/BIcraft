//! Dev aid: the everyday acts of a reader and an author on a report of many pages (G594), one by
//! one, each with its time and its peak of memory.
//!
//! ```text
//! cargo run --release -p bicraft-engine --example many_pages -- MODEL SCALE DIR [ACT…]
//! ```
//!
//! `MODEL` is `star` (a fact and four dimensions), `flat` (one wide table and nothing else) or
//! `chains` (eight facts, each with a chain of three tables, half of them filtering both ways). The report
//! has 100 pages: every tenth holds 60 visuals, 36 of them slicers of sync groups of their own, the
//! others 15; four more slicers are synced over every page. Each page has a group inside a group and
//! a table of many rows, every fifth an image; 300 bookmarks and 1,500 measures. `SCALE` multiplies
//! the pages, the bookmarks and the measures (never what one page holds, nor the rows), so that two
//! runs show what grows faster than the report. The project is written once in `DIR` and kept.
//! `BICRAFT_TURNS=N` turns that many pages at the end instead of 200, for the memory over time.
//! The numbers are indicative: they measure this machine in its current state.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use bicraft_engine::watch::data_pending;
use bicraft_engine::{Session, SnapshotLimits};
use serde_json::{Value, json};

/// Rows of each fact table.
const ROWS: usize = 20_000;
/// Slicer groups found on every page.
const SHARED: usize = 4;
/// Slicer groups found on the pages of 60 visuals only.
const HEAVY_SLICERS: usize = 36;

struct Size {
    pages: usize,
    bookmarks: usize,
    measures: usize,
}

/// A generated model: its tables and relationships, the columns to slice and group by, one column
/// of many values, and the number columns to aggregate.
struct Model {
    bim: Value,
    labels: Vec<(String, String)>,
    long: (String, String),
}

fn column(name: &str, ty: &str) -> Value {
    json!({"name": name, "dataType": ty, "sourceColumn": name, "summarizeBy": "none"})
}

/// A table of `rows` rows made by M: its columns are (name, type, expression of the row number `_`).
fn table(name: &str, rows: usize, columns: &[(String, &str, String)], measures: Vec<Value>) -> Value {
    let lists: Vec<String> = columns
        .iter()
        .map(|(_, _, m)| format!("List.Transform(n, each {m})"))
        .collect();
    let names: Vec<String> = columns.iter().map(|(n, ..)| format!("\"{n}\"")).collect();
    let query = format!(
        "let n = List.Numbers(0, {rows}), t = Table.FromColumns({{{}}}, {{{}}}) in t",
        lists.join(", "),
        names.join(", ")
    );
    json!({"name": name, "columns": columns.iter().map(|(n, t, _)| column(n, t)).collect::<Vec<_>>(),
        "measures": measures,
        "partitions": [{"name": name, "mode": "import", "source": {"type": "m", "expression": query}}]})
}

/// Measure `m` over the number column `amount` of `fact`; two in three read earlier ones.
fn dax(m: usize, fact: &str, amount: &str, label: &(String, String)) -> String {
    let (t, c) = label;
    match m % 6 {
        0 => format!("SUM('{fact}'[{amount}]) * {}", m + 1),
        1 => format!("DIVIDE([M{}], COUNTROWS('{fact}'))", m - 1),
        2 => format!("CALCULATE([M{}], ALL('{t}'[{c}]))", m - 2),
        3 => format!("DIVIDE([M{}], [M{}])", m - 3, m - 1),
        4 => format!("AVERAGE('{fact}'[{amount}]) + {m}"),
        _ => format!("VAR x = [M{}] RETURN IF(x > {m}, x, BLANK())", m - 1),
    }
}

fn measures(n: usize, home: impl Fn(usize) -> (String, String, (String, String))) -> Vec<Value> {
    (0..n)
        .map(|m| {
            // the six of a family share their table
            let (fact, amount, label) = home(m / 6);
            json!({"name": format!("M{m}"), "expression": dax(m, &fact, &amount, &label),
                "formatString": "#,0.0", "displayFolder": format!("Folder {}\\Sub {}", m % 7, m % 3)})
        })
        .collect()
}

fn text(name: &str, prefix: &str, every: usize, of: usize) -> (String, &'static str, String) {
    let row = format!("Number.Mod(Number.IntegerDivide(_, {every}), {of})");
    (name.into(), "string", format!("\"{prefix} \" & Text.From({row})"))
}

fn number(name: &str, of: usize) -> (String, &'static str, String) {
    (name.into(), "int64", format!("Number.Mod(_ * 7919, {of})"))
}

fn label(t: &str, c: &str) -> (String, String) {
    (t.to_string(), c.to_string())
}

fn model(name: &str, size: &Size) -> Result<Model, String> {
    let key = |n: &str| (n.to_string(), "int64", "_".to_string());
    let mut relationships: Vec<Value> = Vec::new();
    let mut relate = |from: &str, column: &str, to: &str, both: bool| {
        let n = relationships.len();
        let mut r = json!({"name": format!("rel-{n}"), "fromTable": from, "fromColumn": column,
            "toTable": to, "toColumn": "Key"});
        if both && let Some(o) = r.as_object_mut() {
            o.insert("crossFilteringBehavior".into(), json!("bothDirections"));
        }
        relationships.push(r);
    };
    let (tables, labels, long) = match name {
        "star" => {
            let dims = [("Product", 2000), ("Store", 200), ("Client", 5000), ("Day", 1461)];
            let mut columns = vec![number("Amount", 997)];
            let mut tables = Vec::new();
            let mut labels = Vec::new();
            for (d, rows) in dims {
                columns.push(number(&format!("{d} key"), rows));
                relate("Sales", &format!("{d} key"), d, false);
                let mut own = vec![key("Key"), text("Name", d, 1, rows)];
                for (k, of) in [3, 5, 8, 12, 20].into_iter().enumerate() {
                    own.push(text(&format!("Level {k}"), d, 1, of));
                    labels.push(label(d, &format!("Level {k}")));
                }
                tables.push(table(d, rows, &own, vec![]));
            }
            let l = labels.clone();
            let own = measures(size.measures, |f| {
                ("Sales".into(), "Amount".into(), l[f % l.len()].clone())
            });
            tables.insert(0, table("Sales", ROWS, &columns, own));
            (tables, labels, label("Client", "Name"))
        }
        "flat" => {
            let mut columns = vec![key("Id"), text("Line", "Line", 1, ROWS)];
            for a in 0..20 {
                columns.push(number(&format!("Amount {a}"), 100 + a * 37));
            }
            let mut labels = Vec::new();
            for c in 0..40 {
                columns.push(text(&format!("Label {c}"), "Value", 1 + c % 7, 3 + c));
                labels.push(label("Everything", &format!("Label {c}")));
            }
            let l = labels.clone();
            let own = measures(size.measures, |f| {
                (
                    "Everything".into(),
                    format!("Amount {}", f % 20),
                    l[f % l.len()].clone(),
                )
            });
            let t = table("Everything", ROWS, &columns, own);
            (vec![t], labels, label("Everything", "Line"))
        }
        "chains" => {
            let mut tables = Vec::new();
            let mut labels = Vec::new();
            for f in 0..8 {
                for (d, rows) in [2000usize, 200, 20].into_iter().enumerate() {
                    let (t, up) = (format!("Chain {f}.{d}"), format!("Chain {f}.{}", d + 1));
                    let mut own = vec![key("Key"), text("Name", &t, 1, rows)];
                    own.push(text("Kind", "Kind", 1, 4 + d + f));
                    labels.push(label(&t, "Kind"));
                    if d < 2 {
                        own.push(number("Up", rows / 10));
                        relate(&t, "Up", &up, f % 2 == 1);
                    }
                    tables.push(table(&t, rows, &own, vec![]));
                }
                relate(&format!("Fact {f}"), "Up", &format!("Chain {f}.0"), false);
            }
            let all = measures(size.measures, |k| {
                let f = k % 8;
                (
                    format!("Fact {f}"),
                    "Amount".into(),
                    label(&format!("Chain {f}.1"), "Kind"),
                )
            });
            for f in 0..8 {
                let own = all
                    .iter()
                    .enumerate()
                    .filter(|(m, _)| m / 6 % 8 == f)
                    .map(|(_, m)| m.clone())
                    .collect();
                let columns = [number("Amount", 997), number("Up", 2000)];
                tables.push(table(&format!("Fact {f}"), ROWS / 4, &columns, own));
            }
            (tables, labels, label("Chain 0.0", "Name"))
        }
        other => return Err(format!("no such model: {other}")),
    };
    let bim = json!({"name": "Many", "compatibilityLevel": 1567, "model": {"culture": "en-US",
        "defaultPowerBIDataSourceVersion": "powerBI_V3", "tables": tables, "relationships": relationships}});
    Ok(Model { bim, labels, long })
}

fn field((t, c): &(String, String)) -> String {
    format!("{t}[{c}]")
}

fn page(p: usize) -> String {
    format!("Page {p}")
}

/// Whether page `p` is one of those of 60 visuals.
fn heavy(p: usize) -> bool {
    p.is_multiple_of(10)
}

/// An SVG picture of its own for page `p`, written in `dir`.
fn picture(p: usize, dir: &Path) -> Result<PathBuf, String> {
    let dots: String = (0..400)
        .map(|i| {
            format!(
                "<circle cx='{}' cy='{}' r='{}'/>",
                (i * 37 + p) % 400,
                (i * 53) % 300,
                1 + (i + p) % 5
            )
        })
        .collect();
    let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='400' height='300'>{dots}</svg>");
    let path = dir.join(format!("picture {p}.svg"));
    std::fs::write(&path, svg).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Adds the report, by the commands a person's clicks run. The names of the visuals come from the
/// answers, so each page is a batch, then its groups and the slicers' sync.
fn report(s: &mut Session, size: &Size, m: &Model, dir: &Path) -> Result<(), String> {
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).map_err(|e| format!("{id}: {e}"));
    let names: Vec<String> = (0..size.pages).map(page).collect();
    // a new report takes at most 100 names
    let (first, more) = names.split_at(names.len().min(100));
    run(s, "report.new", json!({"pages": first}))?;
    for n in more {
        run(s, "page.add", json!({"display_name": n}))?;
    }
    let mut groups: Vec<Vec<Value>> = vec![Vec::new(); SHARED + HEAVY_SLICERS];
    for p in 0..size.pages {
        let slicers = if heavy(p) { SHARED + HEAVY_SLICERS } else { SHARED };
        let charts = if heavy(p) { 20 } else { 11 };
        let mut steps = Vec::new();
        for v in 0..slicers {
            let l = &m.labels[v % m.labels.len()];
            steps.push(
                json!({"page": page(p), "visual_type": "slicer", "x": (v % 20) * 64, "y": v / 20 * 60,
                "width": 62, "height": 58, "fields": [{"role": "Values", "field": field(l)}]}),
            );
        }
        for v in 0..charts {
            let n = p * 20 + v;
            let measure = |k: usize| format!("[M{}]", (n * 7 + k) % size.measures);
            let l = field(&m.labels[n % m.labels.len()]);
            let (kind, fields) = match v % 5 {
                0 if v == 0 => (
                    "tableEx",
                    json!([{"role": "Values", "field": field(&m.long)}, {"role": "Values", "field": measure(0)}]),
                ),
                0 | 1 => ("card", json!([{"role": "Values", "field": measure(0)}])),
                2 => (
                    "clusteredColumnChart",
                    json!([{"role": "Category", "field": l}, {"role": "Y", "field": measure(0)}]),
                ),
                3 => (
                    "pivotTable",
                    json!([{"role": "Rows", "field": l}, {"role": "Values", "field": measure(0)},
                        {"role": "Values", "field": measure(1)}]),
                ),
                _ => (
                    "lineChart",
                    json!([{"role": "Category", "field": l}, {"role": "Y", "field": measure(2)}]),
                ),
            };
            steps.push(
                json!({"page": page(p), "visual_type": kind, "x": (v % 5) * 256, "y": 130 + v / 5 * 145,
                "width": 250, "height": 140, "fields": fields}),
            );
        }
        let steps: Vec<(String, Value)> = steps.into_iter().map(|p| ("visual.add".into(), p)).collect();
        let made = s.batch_atomic(&steps).map_err(|e| format!("page {p}: {e:?}"))?;
        let made: Vec<String> = made
            .iter()
            .filter_map(|v| v["visual"].as_str().map(str::to_string))
            .collect();
        if made.len() != steps.len() {
            return Err(format!(
                "page {p}: {} visuals named of {}",
                made.len(),
                steps.len()
            ));
        }
        for (g, v) in made.iter().take(slicers).enumerate() {
            groups[g].push(json!({"page": page(p), "visual": v}));
        }
        let charts = &made[slicers..];
        let inner = run(
            s,
            "visual.group",
            json!({"page": page(p), "visuals": [charts[1], charts[2]], "display_name": "Inner"}),
        )?;
        run(
            s,
            "visual.group",
            json!({"page": page(p), "visuals": [inner["group"], charts[3]], "display_name": "Outer"}),
        )?;
        if p % 5 == 0 {
            run(
                s,
                "image.add",
                json!({"page": page(p), "path": picture(p, dir)?,
                    "x": 1000, "y": 560, "width": 200, "height": 150}),
            )?;
        }
    }
    for (g, segments) in groups.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
        run(
            s,
            "slicer.set_sync",
            json!({"segments": segments, "group": format!("Group {g}")}),
        )?;
    }
    for b in 0..size.bookmarks {
        run(
            s,
            "view.interact",
            json!({"action": "page", "page": page(b % size.pages)}),
        )?;
        run(
            s,
            "bookmark.capture",
            json!({"display_name": format!("Bookmark {b}"), "current_page": true}),
        )?;
    }
    run(s, "view.interact", json!({"action": "reset"}))?;
    Ok(())
}

/// A number of `/proc/self/status`, in MB (Linux; 0 elsewhere).
fn status(name: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))
        .and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or(0)
        / 1024
}

/// The page shown with all its data, as the window asks for it.
fn shown(s: &Session) -> Result<usize, String> {
    let limits = SnapshotLimits {
        shown_page_only: true,
        validate: false,
        data_budget_ms: 60_000,
        ..SnapshotLimits::default()
    };
    Ok(s.snapshot_with(&limits).to_string().len())
}

struct Bench {
    s: Session,
    only: Vec<String>,
}

impl Bench {
    /// Runs `act` `n` times and prints the mean time of one.
    fn timed<T>(
        &mut self,
        act: &str,
        n: usize,
        mut run: impl FnMut(&mut Session, usize) -> Result<T, String>,
    ) -> Option<T> {
        if !self.only.is_empty() && !self.only.iter().any(|o| act.starts_with(o.as_str())) {
            return None;
        }
        let _ = std::fs::write("/proc/self/clear_refs", "5");
        let start = Instant::now();
        let mut out = Err("not run".to_string());
        for i in 0..n {
            out = run(&mut self.s, i);
            if out.is_err() {
                break;
            }
        }
        let ms = start.elapsed().as_secs_f64() * 1000.0 / n.max(1) as f64;
        let note = match &out {
            Ok(_) => String::new(),
            Err(e) => format!("  FAILED {}", e.chars().take(200).collect::<String>()),
        };
        println!("{act:<22} {ms:>10.1} ms {:>7} MB{note}", status("VmHWM"));
        out.ok()
    }

    fn act(&mut self, act: &str, id: &str, params: Value) -> Option<Value> {
        self.timed(act, 1, |s, _| s.execute(id, &params))
    }
}

fn turn(s: &mut Session, p: usize) -> Result<usize, String> {
    s.execute("view.interact", &json!({"action": "page", "page": page(p)}))?;
    shown(s)
}

fn first_slicer(s: &Session, p: usize) -> Result<String, String> {
    s.report
        .as_ref()
        .and_then(|r| r.pages.get(p))
        .and_then(|p| {
            p.visuals
                .iter()
                .find(|v| v.visual_type.as_deref() == Some("slicer"))
        })
        .map(|v| v.name.clone())
        .ok_or_else(|| "no slicer".into())
}

fn run(args: &[String]) -> Result<(), String> {
    let [name, scale, dir, only @ ..] = args else {
        return Err("usage: many_pages star|flat|chains SCALE DIR [ACT…]".into());
    };
    let k: f64 = scale.parse().map_err(|_| format!("not a scale: {scale}"))?;
    let n = |full: usize| ((full as f64 * k).round() as usize).max(6);
    let size = Size {
        pages: n(100),
        // (a report holds at most 1,000)
        bookmarks: n(300).min(1000),
        measures: n(1500),
    };
    let m = model(name, &size)?;
    let root = Path::new(dir).join(format!("{name}-{scale}"));
    let project = root.join("base/Many.pbip");
    println!("{name} × {scale}");
    if !project.exists() {
        std::fs::create_dir_all(root.join("base")).map_err(|e| e.to_string())?;
        let bim = root.join("model.bim");
        std::fs::write(&bim, m.bim.to_string()).map_err(|e| e.to_string())?;
        let mut made = Bench {
            s: Session::new(),
            only: vec![],
        };
        made.act("make: open bim", "file.open", json!({"path": bim}));
        made.timed("make: report", 1, |s, _| report(s, &size, &m, &root))
            .ok_or("no report")?;
        made.act("make: save", "file.save_as", json!({"path": project}))
            .ok_or("not saved")?;
    }
    let mut b = Bench {
        s: Session::new(),
        only: vec![],
    };
    b.act("open", "file.open", json!({"path": project}))
        .ok_or("the project does not open")?;
    b.only = only.to_vec();
    let visuals: usize =
        b.s.report
            .iter()
            .flat_map(|r| &r.pages)
            .map(|p| p.visuals.len())
            .sum();
    println!("{} pages, {visuals} visuals", size.pages);
    b.timed("layout", 1, |s, _| {
        Ok(s.snapshot_with(&SnapshotLimits {
            data_budget_ms: 0,
            validate: false,
            ..SnapshotLimits::default()
        })
        .to_string()
        .len())
    });
    b.timed("first page", 1, |s, _| shown(s));
    b.timed("rest", 1, |s, _| {
        for _ in 0..600 {
            if !data_pending(&s.snapshot()) {
                return Ok(());
            }
        }
        Err("visuals still wait".into())
    });
    b.timed("whole again", 3, |s, _| Ok(s.snapshot().to_string().len()));
    b.timed("turn a page", 10, |s, i| turn(s, (i * 3 + 1) % size.pages));
    b.timed("slicer click", 5, |s, i| {
        let v = first_slicer(s, 1)?;
        let value = format!(
            "{} {}",
            if name == "chains" {
                "Kind"
            } else if name == "flat" {
                "Value"
            } else {
                "Product"
            },
            i % 3
        );
        s.execute(
            "view.interact",
            &json!({"action": "slicer_toggle", "page": page(1), "visual": v, "value": value}),
        )?;
        turn(s, 1)
    });
    b.timed("turn, sliced", 10, |s, i| turn(s, (i * 3 + 1) % size.pages));
    b.act("clear", "view.interact", json!({"action": "reset"}));
    b.timed("apply bookmark", 5, |s, i| {
        s.execute("bookmark.apply", &json!({"bookmark": format!("Bookmark {i}")}))
    });
    b.timed("move a visual", 5, |s, i| {
        let v = first_slicer(s, 1)?;
        s.execute(
            "visual.move",
            &json!({"page": page(1), "visuals": [{"visual": v, "x": 3 + i, "y": 5}]}),
        )
    });
    b.timed("its picture", 1, |s, _| shown(s));
    b.timed("undo", 5, |s, _| s.execute("edit.undo", &json!({})));
    b.timed("redo", 5, |s, _| s.execute("edit.redo", &json!({})));
    b.timed("edit a measure", 3, |s, i| {
        s.execute(
            "measure.set",
            &json!({"name": "M1", "format_string": format!("0.{}", "0".repeat(i + 1))}),
        )
    });
    b.timed("rename a measure", 1, |s, _| {
        s.execute("measure.rename", &json!({"name": "M0", "new_name": "Base"}))
    });
    b.act("undo the rename", "edit.undo", json!({}));
    b.act(
        "capture bookmark",
        "bookmark.capture",
        json!({"display_name": "One more"}),
    );
    b.act("bookmark list", "bookmark.list", json!({}));
    b.act("sync list", "slicer.sync_list", json!({}));
    b.act("move a page", "page.move", json!({"page": page(1), "index": 3}));
    b.act("delete a page", "page.remove", json!({"page": page(2)}));
    b.act("its undo", "edit.undo", json!({}));
    let kept = b.s.execute("edit.history", &json!({}))?;
    println!("undo steps kept: {}", kept["undo"].as_array().map_or(0, Vec::len));
    b.act("report.validate", "report.validate", json!({}));
    b.act("unused", "model.unused", json!({}));
    b.act("analyze", "model.analyze", json!({}));
    let copy = root.join(format!("copy-{}", std::process::id()));
    b.act(
        "save as pbip",
        "file.save_as",
        json!({"path": copy.join("Copy.pbip")}),
    );
    b.act("edit, saved", "page.add", json!({"display_name": "More"}));
    b.act("save pbip", "file.save", json!({}));
    b.act(
        "export pdf",
        "report.export_pdf",
        json!({"out": copy.join("report.pdf")}),
    );
    b.act(
        "export pages",
        "report.render",
        json!({"out": copy.join("png"), "page": page(0)}),
    );
    b.act(
        "save as pbix",
        "file.save_as",
        json!({"path": copy.join("copy.pbix"), "overwrite": true}),
    );
    b.act("open pbix", "file.open", json!({"path": copy.join("copy.pbix")}));
    b.act("edit pbix", "page.add", json!({"display_name": "Again"}));
    b.act("save pbix", "file.save", json!({}));
    let turns: usize = std::env::var("BICRAFT_TURNS")
        .ok()
        .and_then(|t| t.parse().ok())
        .unwrap_or(200);
    for quarter in 1..=4 {
        b.timed("turning", turns / 4, |s, i| {
            turn(s, (i * 7 + quarter) % size.pages)
        });
        println!("  resident after {}: {} MB", turns * quarter / 4, status("VmRSS"));
    }
    if copy.exists() {
        std::fs::remove_dir_all(&copy).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("many_pages: {e}");
            ExitCode::FAILURE
        }
    }
}
