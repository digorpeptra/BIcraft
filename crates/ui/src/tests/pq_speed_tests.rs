//! The Power Query editor on a long query over a large file (G221): a query of 30 applied steps
//! (filters, added columns, a merge, a group by, renames, type changes) over a generated CSV
//! file, driven as the window drives it, each command run on an engine session and timed. Each
//! action of the editor (opening it, selecting steps, renaming a step or the query, moving a step,
//! adding one, editing step 3) is measured by the evaluations it runs (`query.preview`,
//! `query.folding`, …) and their time; the tests assert the counts, never the times.
//!
//! `BICRAFT_PQ_BENCH_ROWS` sets the file's rows (default [`ROWS`]); the measured table of
//! docs/history/gaps-done.md (G221) is a release run of 1,000,000 rows:
//! `BICRAFT_PQ_BENCH_ROWS=1000000 cargo test --release -p bicraft-ui pq_speed -- --nocapture`.

use std::cell::{Cell, RefCell};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::harness;
use crate::App;
use crate::pq_editor;
use crate::shell::{Caps, Shell};
use crate::source::{Driver, Link, Loaded, Request, Running, Update};

/// Rows of the generated file in the gate.
const ROWS: usize = 20_000;

/// The commands that evaluate M (the others only parse or rewrite the query's text).
const EVALUATING: &[&str] = &[
    "query.preview",
    "query.folding",
    "query.profile",
    "query.step_diff",
    "query.native",
    "query.diagnose",
    "query.expand_columns",
    "query.export",
];

/// The 30 steps of the measured query (after `Source`, the file read).
const STEPS: &[(&str, &str)] = &[
    (
        "Promoted",
        "Table.PromoteHeaders(Source, [PromoteAllScalars = true])",
    ),
    (
        "Typed",
        "Table.TransformColumnTypes(Promoted, {{\"Id\", Int64.Type}, {\"Product\", type text}, {\"Region\", type text}, {\"Amount\", type number}, {\"Qty\", Int64.Type}, {\"Date\", type date}})",
    ),
    ("Kept", "Table.SelectRows(Typed, each [Qty] > 1)"),
    (
        "Total",
        "Table.AddColumn(Kept, \"Total\", each [Amount] * [Qty], type number)",
    ),
    (
        "Year",
        "Table.AddColumn(Total, \"Year\", each Date.Year([Date]), Int64.Type)",
    ),
    ("Item", "Table.RenameColumns(Year, {{\"Product\", \"Item\"}})"),
    ("Priced", "Table.SelectRows(Item, each [Amount] > 5)"),
    (
        "Band",
        "Table.AddColumn(Priced, \"Band\", each if [Total] > 100 then \"High\" else \"Low\", type text)",
    ),
    (
        "Upper",
        "Table.TransformColumns(Band, {{\"Item\", Text.Upper, type text}})",
    ),
    (
        "Merged",
        "Table.NestedJoin(Upper, {\"Region\"}, Regions, {\"Region\"}, \"R\", JoinKind.LeftOuter)",
    ),
    (
        "Expanded",
        "Table.ExpandTableColumn(Merged, \"R\", {\"Country\"}, {\"Country\"})",
    ),
    (
        "Nation",
        "Table.RenameColumns(Expanded, {{\"Country\", \"Nation\"}})",
    ),
    (
        "Big",
        "Table.AddColumn(Nation, \"Big\", each [Qty] >= 5, type logical)",
    ),
    (
        "YearText",
        "Table.TransformColumnTypes(Big, {{\"Year\", type text}})",
    ),
    ("Dropped", "Table.RemoveColumns(YearText, {\"Big\"})"),
    ("Known", "Table.SelectRows(Dropped, each [Nation] <> null)"),
    (
        "Half",
        "Table.AddColumn(Known, \"Half\", each [Total] / 2, type number)",
    ),
    (
        "Ordered",
        "Table.ReorderColumns(Half, {\"Id\", \"Item\", \"Region\", \"Nation\", \"Amount\", \"Qty\", \"Total\", \"Half\", \"Date\", \"Year\", \"Band\"})",
    ),
    (
        "HalfTotal",
        "Table.RenameColumns(Ordered, {{\"Half\", \"HalfTotal\"}})",
    ),
    (
        "Grouped",
        "Table.Group(HalfTotal, {\"Region\", \"Band\"}, {{\"Rows\", each Table.RowCount(_), Int64.Type}, {\"Sum\", each List.Sum([Total]), type number}})",
    ),
    ("Sorted", "Table.Sort(Grouped, {{\"Sum\", Order.Descending}})"),
    (
        "Avg",
        "Table.AddColumn(Sorted, \"Avg\", each [Sum] / [Rows], type number)",
    ),
    (
        "Rounded",
        "Table.TransformColumns(Avg, {{\"Avg\", each Number.Round(_, 2), type number}})",
    ),
    ("Count", "Table.RenameColumns(Rounded, {{\"Rows\", \"Count\"}})"),
    ("Some", "Table.SelectRows(Count, each [Count] > 0)"),
    ("Rank", "Table.AddIndexColumn(Some, \"Rank\", 1, 1, Int64.Type)"),
    (
        "CountNumber",
        "Table.TransformColumnTypes(Rank, {{\"Count\", type number}})",
    ),
    (
        "Lower",
        "Table.TransformColumns(CountNumber, {{\"Band\", Text.Lower, type text}})",
    ),
    ("Final", "Table.RenameColumns(Lower, {{\"Band\", \"Level\"}})"),
];

/// The query's M: the file read, then [`STEPS`].
fn query() -> String {
    let mut m = String::from(
        "let\n    Source = Csv.Document(File.Contents(\"sales.csv\"), [Delimiter = \",\", Encoding = 65001, QuoteStyle = QuoteStyle.None])",
    );
    for (name, expr) in STEPS {
        m.push_str(&format!(",\n    {name} = {expr}"));
    }
    m.push_str("\nin\n    Final");
    m
}

/// A new folder holding `sales.csv` (`rows` rows) and `regions.csv`.
fn data_folder(rows: usize) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "bicraft-pq-speed-{}-{rows}-{}",
        std::process::id(),
        Instant::now().elapsed().as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("the folder");
    let file = std::fs::File::create(dir.join("sales.csv")).expect("sales.csv");
    let mut w = std::io::BufWriter::new(file);
    writeln!(w, "Id,Product,Region,Amount,Qty,Date").expect("write");
    for i in 0..rows {
        writeln!(
            w,
            "{i},Product {},Region {},{}.{},{},2024-{:02}-{:02}",
            (i * 7) % 500,
            i % 12,
            (i * 37) % 1000,
            i % 10,
            i % 9 + 1,
            i % 12 + 1,
            i % 28 + 1
        )
        .expect("write");
    }
    w.flush().expect("flush");
    let mut r = String::from("Region,Country\n");
    for i in 0..12 {
        r.push_str(&format!("Region {i},Country {}\n", i % 4));
    }
    std::fs::write(dir.join("regions.csv"), r).expect("regions.csv");
    dir
}

/// Table Sales (the 30-step query, not loaded) and query Regions, reading `dir`.
fn session(dir: &Path) -> Session {
    let mut s = Session::new();
    s.data_root = Some(dir.to_path_buf());
    let regions = "let\n    Source = Csv.Document(File.Contents(\"regions.csv\"), [Delimiter = \",\", Encoding = 65001]),\n    Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars = true])\nin\n    Promoted";
    for (id, p) in [
        ("model.new", json!({"name": "Speed"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": query()}}),
        ),
        (
            "expression.add",
            json!({"name": "Regions", "expression": regions}),
        ),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// Each command run, its time on the session and its answer.
type Log = Rc<RefCell<Vec<(String, Duration, Result<Value, String>)>>>;

/// A driven source over an engine session: each command runs at once and is logged with its
/// time; the snapshot is sent again when the session changed, as the desktop's local source does.
struct Timed {
    session: RefCell<Session>,
    link: Link,
    seq: Cell<u64>,
    log: Log,
}

impl Timed {
    fn publish(&self) {
        let snap = self.session.borrow().snapshot();
        self.seq.set(self.seq.get() + 1);
        self.link.send(Update::Snapshot(Loaded {
            snap: Arc::new(snap),
            assets: Arc::new(Default::default()),
            seq: self.seq.get(),
        }));
    }
}

impl Driver for Timed {
    fn request(&self, r: Request) {
        if let Request::Command { tag, id, params } = r {
            let before = self.session.borrow().revision;
            let t = Instant::now();
            let result = self.session.borrow_mut().execute(&id, &params);
            self.log.borrow_mut().push((id, t.elapsed(), result.clone()));
            if self.session.borrow().revision != before {
                self.publish();
            }
            self.link.send(Update::Ran { tag, result });
        }
    }
}

/// The editor's window over [`session`] of a file of `rows` rows; the log of its commands.
fn app(rows: usize) -> (Harness<'static, App>, Log, PathBuf) {
    let dir = data_folder(rows);
    let log: Log = Rc::new(RefCell::new(Vec::new()));
    let (d, l) = (dir.clone(), Rc::clone(&log));
    let shell = Shell::new(Caps::DESKTOP, move |_o, link| {
        let t = Timed {
            session: RefCell::new(session(&d)),
            link,
            seq: Cell::new(0),
            log: Rc::clone(&l),
        };
        t.publish();
        Running::Driven(Box::new(t))
    });
    let mut app = App::new("en-US", shell);
    app.open_path(Path::new("speed.pbip"));
    let mut h = harness(app, (1500.0, 950.0));
    for _ in 0..200 {
        h.step();
        if h.state().loaded.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    (h, log, dir)
}

/// What one action ran: its evaluations by command, their time, the wall time.
struct Measure {
    action: &'static str,
    /// Each evaluating command: its id, runs and time.
    evaluations: Vec<(String, usize, Duration)>,
    evaluating: Duration,
    wall: Duration,
    /// The answers of the previews read.
    previews: Vec<Value>,
}

impl Measure {
    fn count(&self, id: &str) -> usize {
        self.evaluations.iter().find(|e| e.0 == id).map_or(0, |e| e.1)
    }

    fn total(&self) -> usize {
        self.evaluations.iter().map(|e| e.1).sum()
    }
}

fn editor<'a>(h: &'a Harness<'_, App>) -> &'a pq_editor::Editor {
    h.state().cmd.pq.as_ref().expect("the editor is open")
}

/// Whether the editor shows the preview of the step it shows, with nothing left to answer.
fn settled(h: &Harness<'_, App>) -> bool {
    h.state().cmd.pq.as_ref().is_some_and(|e| {
        !e.busy
            && e.step.is_some()
            && e.preview.is_some()
            && e.selected
                .and_then(|i| e.queries.get(i))
                .is_some_and(|q| q.steps.is_some() && q.folding.is_some())
    })
}

/// Runs `act` and the frames until the editor settles; what it evaluated.
fn measure(
    h: &mut Harness<'static, App>,
    log: &Log,
    action: &'static str,
    act: impl FnOnce(&mut App),
) -> Measure {
    log.borrow_mut().clear();
    let t = Instant::now();
    act(h.state_mut());
    for _ in 0..400 {
        h.step();
        if settled(h) {
            break;
        }
    }
    steps(h, 3);
    let wall = t.elapsed();
    assert!(settled(h), "{action}: the editor never settled");
    if let Some(Err(e)) = &editor(h).preview {
        panic!("{action}: the preview failed: {e}");
    }
    let mut evaluations: Vec<(String, usize, Duration)> = Vec::new();
    let mut evaluating = Duration::ZERO;
    let mut previews = Vec::new();
    for (id, d, r) in log.borrow().iter() {
        if !EVALUATING.contains(&id.as_str()) {
            continue;
        }
        if id == pq_editor::PREVIEW
            && let Ok(v) = r
        {
            previews.push(v.clone());
        }
        evaluating += *d;
        match evaluations.iter_mut().find(|e| e.0 == *id) {
            Some(e) => {
                e.1 += 1;
                e.2 += *d;
            }
            None => evaluations.push((id.clone(), 1, *d)),
        }
    }
    Measure {
        action,
        evaluations,
        evaluating,
        wall,
        previews,
    }
}

fn step_name(h: &Harness<'_, App>, i: usize) -> String {
    let e = editor(h);
    e.selected
        .and_then(|q| e.queries.get(q))
        .and_then(|q| q.steps.as_ref())
        .and_then(|s| s.get(i))
        .map(|s| s.name.clone())
        .expect("the step")
}

fn last_step(h: &Harness<'_, App>) -> String {
    let e = editor(h);
    e.selected
        .and_then(|q| e.queries.get(q))
        .and_then(|q| q.steps.as_ref())
        .and_then(|s| s.last())
        .map(|s| s.name.clone())
        .expect("the step")
}

/// Every action of the measured table, in order, on a file of `rows` rows.
fn run(rows: usize) -> Vec<Measure> {
    let (mut h, log, dir) = app(rows);
    let mut out = Vec::new();
    out.push(measure(&mut h, &log, "open the editor (last step shown)", |a| {
        pq_editor::open_on(a, Some("Sales".into()));
    }));
    let shown = editor(&h).preview.clone();
    let middle = step_name(&h, 20);
    out.push(measure(&mut h, &log, "select step 20 (not yet shown)", |a| {
        pq_editor::select_step(a, &middle);
    }));
    let last = last_step(&h);
    out.push(measure(
        &mut h,
        &log,
        "select the last step (already shown)",
        |a| {
            pq_editor::select_step(a, &last);
        },
    ));
    assert_eq!(editor(&h).preview, shown, "the same rows");
    // five steps clicked one after the other, before any preview answers
    let clicked: Vec<String> = (5..10).map(|i| step_name(&h, i)).collect();
    out.push(measure(&mut h, &log, "click five steps in a row", |a| {
        for s in &clicked {
            pq_editor::select_step(a, s);
        }
    }));
    assert_eq!(editor(&h).step.as_ref(), clicked.last(), "the step clicked last");
    let shown = editor(&h).preview.clone();
    out.push(measure(&mut h, &log, "rename the step shown", |a| {
        pq_editor::rename_step(a, "Renamed step");
    }));
    assert_eq!(editor(&h).step.as_deref(), Some("Renamed step"));
    assert_eq!(editor(&h).preview, shown, "a renamed step's rows");
    out.push(measure(&mut h, &log, "rename the query", |a| {
        pq_editor::rename_query(a, "Sales data");
    }));
    assert_eq!(editor(&h).preview, shown, "a renamed query's rows");
    let moved = step_name(&h, 28);
    out.push(measure(&mut h, &log, "move step 28 up", |a| {
        pq_editor::edit(a, pq_editor::MOVE_STEP, json!({"step": moved, "to": "up"}));
    }));
    out.push(measure(&mut h, &log, "add a step at the end", |a| {
        pq_editor::transform(a, json!({"kind": "remove_columns", "columns": ["Avg"]}));
    }));
    // a step below the group by edited (same values): the steps above it are read from the
    // tables the previews before kept, none evaluated again
    out.push(measure(&mut h, &log, "edit a step below the group by", |a| {
        pq_editor::edit(
            a,
            pq_editor::EDIT_STEP,
            json!({"step": "Avg", "formula": "Table.AddColumn(Sorted, \"Avg\", each ([Sum] / [Rows]) + 0, type number)"}),
        );
    }));
    let added = editor(&h).preview.clone();
    let third = step_name(&h, 3);
    out.push(measure(&mut h, &log, "edit step 3", |a| {
        pq_editor::edit(
            a,
            pq_editor::EDIT_STEP,
            json!({"step": third, "formula": "Table.SelectRows(Typed, each [Qty] > 2)"}),
        );
    }));
    // the steps below the edit are read again, not taken from before it
    let edited = last_step(&h);
    measure(&mut h, &log, "select the last step after the edit", |a| {
        pq_editor::select_step(a, &edited);
    });
    assert_ne!(editor(&h).preview, added, "the last step after step 3 changed");
    println!("Power Query editor, {rows} rows, 30 steps");
    println!("| action | evaluations | evaluating (ms) | wall (ms) |");
    for m in &out {
        let what: Vec<String> = m
            .evaluations
            .iter()
            .map(|(id, n, d)| format!("{n} {id} ({} ms)", d.as_millis()))
            .collect();
        println!(
            "| {} | {} | {} | {} |",
            m.action,
            if what.is_empty() {
                "none".into()
            } else {
                what.join(", ")
            },
            m.evaluating.as_millis(),
            m.wall.as_millis()
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
    out
}

fn rows() -> usize {
    bicraft_env::var("BICRAFT_PQ_BENCH_ROWS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(ROWS)
}

#[test]
fn a_long_query_over_a_large_file_evaluates_only_what_changed() {
    let m = run(rows());
    let by = |a: &str| m.iter().find(|x| x.action == a).expect("measured");
    // a step shown again, a renamed step and a renamed query: nothing evaluated
    for a in [
        "select the last step (already shown)",
        "rename the step shown",
        "rename the query",
    ] {
        assert_eq!(by(a).total(), 0, "{a}: {:?}", by(a).evaluations);
    }
    // a run of clicks: the step clicked first (already being read) and the one clicked last
    let run = by("click five steps in a row");
    assert_eq!(run.count("query.preview"), 2, "{:?}", run.evaluations);
    // an edit: the step shown, once
    for a in [
        "move step 28 up",
        "add a step at the end",
        "edit a step below the group by",
        "edit step 3",
    ] {
        assert_eq!(by(a).count("query.preview"), 1, "{a}: {:?}", by(a).evaluations);
    }
    let names = |v: &Value, key: &str| -> Vec<String> {
        v[key]
            .as_array()
            .map(|a| a.iter().filter_map(|s| s.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    };
    // step 9 renamed before the move: the tables kept below it are still found
    let moved = by("move step 28 up").previews.first().expect("the answer");
    assert!(names(moved, "kept_steps").iter().any(|s| s == "Rank"), "{moved}");
    assert!(
        !names(moved, "evaluated_steps").iter().any(|s| s == "Grouped"),
        "a renamed step's readers evaluated again: {moved}"
    );
    // the steps above the edited one: read from the kept tables, evaluated zero times
    let below = by("edit a step below the group by");
    let answer = below.previews.first().expect("the preview's answer");
    let above: Vec<&str> = std::iter::once("Source")
        .chain(STEPS.iter().map(|(n, _)| *n))
        .take_while(|n| *n != "Avg")
        // step 9 was renamed
        .chain(std::iter::once("Renamed step"))
        .collect();
    let evaluated = names(answer, "evaluated_steps");
    assert!(evaluated.iter().any(|s| s == "Avg"), "{answer}");
    assert!(
        evaluated.iter().all(|s| !above.contains(&s.as_str())),
        "steps above the edit evaluated again: {evaluated:?}"
    );
    assert!(
        names(answer, "kept_steps").iter().any(|s| s == "Sorted"),
        "{answer}"
    );
}

/// Columns of table Wide, and how many of them are picked.
const WIDE: usize = 60;
const PICKED: usize = 50;

/// Table Wide: [`WIDE`] text columns `C1`… of three rows of `a`.
fn wide_session() -> Session {
    let names: Vec<String> = (1..=WIDE).map(|i| format!("\"C{i}\"")).collect();
    let row = vec!["\"a\""; WIDE].join(", ");
    let m = format!(
        "let\n    Source = #table({{{}}}, {{{{{row}}}, {{{row}}}, {{{row}}}}})\nin\n    Source",
        names.join(", ")
    );
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Wide"})),
        ("table.import", json!({"name": "Wide", "m": m})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

/// The frames until the editor shows a preview of its step with nothing left to answer.
fn shown(h: &mut Harness<'static, App>, what: &str) -> Vec<String> {
    for _ in 0..400 {
        h.step();
        let e = editor(h);
        if !e.busy && e.step.is_some() && matches!(e.preview, Some(Ok(_))) {
            break;
        }
    }
    steps(h, 2);
    match &editor(h).preview {
        Some(Ok(p)) => p.columns.iter().map(|c| c.0.clone()).collect(),
        other => panic!("{what}: {other:?}"),
    }
}

/// Picks the first [`PICKED`] columns, as clicks on their headers would.
fn pick(h: &mut Harness<'static, App>) {
    if let Some(e) = h.state_mut().cmd.pq.as_mut() {
        e.columns = (1..=PICKED).map(|i| format!("C{i}")).collect();
    }
    steps(h, 2);
}

/// The step the last `query.apply_step` added, and the columns it names.
fn applied(h: &Harness<'_, App>) -> (Value, usize) {
    let p = h
        .state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == pq_editor::APPLY_STEP)
        .map(|c| c.params.clone())
        .expect("a step added");
    let n = p["step"]["columns"].as_array().map_or(0, Vec::len);
    (p["step"].clone(), n)
}

/// Removes the step shown (the one the action added).
fn undo_step(h: &mut Harness<'static, App>) {
    let step = editor(h).step.clone().expect("a step");
    pq_editor::edit(h.state_mut(), pq_editor::REMOVE_STEP, json!({"step": step}));
    shown(h, "the step removed");
}

#[test]
fn column_actions_take_every_picked_column() {
    let shell = super::backstage_tests::engine_shell(Caps::DESKTOP, wide_session);
    let mut app = App::new("en-US", shell);
    app.open_path(Path::new("wide.pbip"));
    let mut h = harness(app, (1500.0, 950.0));
    for _ in 0..200 {
        h.step();
        if h.state().loaded.is_some() {
            break;
        }
    }
    pq_editor::open_on(h.state_mut(), Some("Wide".into()));
    assert_eq!(shown(&mut h, "opened").len(), WIDE);

    // Home › Remove columns
    pick(&mut h);
    h.get_by_label("Remove columns").click();
    let left = shown(&mut h, "Remove columns");
    assert_eq!(applied(&h).1, PICKED, "{:?}", applied(&h).0);
    assert_eq!(left.len(), WIDE - PICKED, "{left:?}");
    undo_step(&mut h);

    // Home › Change type, its form
    pick(&mut h);
    h.get_by_label("Change type").click();
    steps(&mut h, 3);
    h.get_by_label("OK").click();
    shown(&mut h, "Change type");
    assert_eq!(applied(&h).1, PICKED, "{:?}", applied(&h).0);
    assert_eq!(applied(&h).0["kind"], "change_type");
    undo_step(&mut h);

    // Home › Replace values, its form
    pick(&mut h);
    h.get_by_label("Replace values").click();
    steps(&mut h, 3);
    for (label, text) in [("Value to find", "a"), ("Replace with", "b")] {
        h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
            .click();
        steps(&mut h, 2);
        h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
            .type_text(text);
        steps(&mut h, 2);
    }
    h.get_by_label("OK").click();
    shown(&mut h, "Replace values");
    assert_eq!(applied(&h).1, PICKED, "{:?}", applied(&h).0);
    let rows = match &editor(&h).preview {
        Some(Ok(p)) => p.rows.clone(),
        other => panic!("{other:?}"),
    };
    let replaced = rows
        .first()
        .map_or(0, |r| r.iter().filter(|v| **v == json!("b")).count());
    assert_eq!(replaced, PICKED, "{rows:?}");
    undo_step(&mut h);

    // a picked column's header menu › Remove columns
    pick(&mut h);
    h.get_all_by_label("C1").last().expect("C1").click_secondary();
    steps(&mut h, 3);
    h.get_all_by_label("Remove columns")
        .last()
        .expect("the menu item")
        .click();
    let left = shown(&mut h, "the header menu's Remove columns");
    assert_eq!(applied(&h).1, PICKED, "{:?}", applied(&h).0);
    assert_eq!(left.len(), WIDE - PICKED, "{left:?}");
}

/// A source over an engine session that runs every command at once but holds the previews until
/// the test releases them, so a preview is still "running" when a newer one is wanted.
struct Held {
    session: RefCell<Session>,
    link: Link,
    seq: Cell<u64>,
    held: RefCell<Vec<(u64, String, Value)>>,
}

impl Held {
    fn publish(&self) {
        let snap = self.session.borrow().snapshot();
        self.seq.set(self.seq.get() + 1);
        self.link.send(Update::Snapshot(Loaded {
            snap: Arc::new(snap),
            assets: Arc::new(Default::default()),
            seq: self.seq.get(),
        }));
    }

    /// Runs one command as the desktop's local source does: with its own cancel flag.
    fn run(&self, tag: u64, id: &str, params: &Value) -> Result<Value, String> {
        let before = self.session.borrow().revision;
        let flag = self.link.calls.flag(tag);
        let result = self.session.borrow_mut().execute_with_cancel(id, params, flag);
        self.link.calls.done(tag);
        if self.session.borrow().revision != before {
            self.publish();
        }
        self.link.send(Update::Ran {
            tag,
            result: result.clone(),
        });
        result
    }

    /// Runs the previews held, in the order sent; their answers.
    fn release(&self) -> Vec<Result<Value, String>> {
        let held = std::mem::take(&mut *self.held.borrow_mut());
        held.into_iter()
            .map(|(tag, id, params)| self.run(tag, &id, &params))
            .collect()
    }
}

struct HeldDriver(Rc<Held>);

impl Driver for HeldDriver {
    fn request(&self, r: Request) {
        if let Request::Command { tag, id, params } = r {
            if id == pq_editor::PREVIEW {
                self.0.held.borrow_mut().push((tag, id, params));
            } else {
                let _ = self.0.run(tag, &id, &params);
            }
        }
    }
}

/// Frames until a preview is held.
fn until_held(h: &mut Harness<'static, App>, source: &Held, what: &str) {
    for _ in 0..200 {
        h.step();
        if !source.held.borrow().is_empty() {
            return;
        }
    }
    panic!("{what}: no preview was asked");
}

#[test]
fn a_newer_step_shown_stops_the_preview_being_read() {
    let dir = data_folder(2_000);
    let slot: Rc<RefCell<Option<Rc<Held>>>> = Rc::default();
    let (d, s) = (dir.clone(), Rc::clone(&slot));
    let shell = Shell::new(Caps::DESKTOP, move |_o, link| {
        let source = Rc::new(Held {
            session: RefCell::new(session(&d)),
            link,
            seq: Cell::new(0),
            held: RefCell::default(),
        });
        source.publish();
        *s.borrow_mut() = Some(Rc::clone(&source));
        Running::Driven(Box::new(HeldDriver(source)))
    });
    let mut app = App::new("en-US", shell);
    app.open_path(Path::new("speed.pbip"));
    let mut h = harness(app, (1500.0, 950.0));
    for _ in 0..200 {
        h.step();
        if h.state().loaded.is_some() {
            break;
        }
    }
    let source = slot.borrow().clone().expect("the source");
    pq_editor::open_on(h.state_mut(), Some("Sales".into()));
    until_held(&mut h, &source, "the last step");
    // another step shown while the last one is read: that read stops, the step shown is read
    pq_editor::select_step(h.state_mut(), "Grouped");
    steps(&mut h, 2);
    let first = source.release();
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(
        first.first().and_then(|r| r.as_ref().err()).map(String::as_str),
        Some("cancelled by the client"),
        "the preview of a step no longer shown ran to its end"
    );
    until_held(&mut h, &source, "the step shown");
    let next = source.release();
    assert!(matches!(next.as_slice(), [Ok(_)]), "{next:?}");
    for _ in 0..50 {
        h.step();
    }
    let e = editor(&h);
    assert_eq!(e.step.as_deref(), Some("Grouped"));
    assert!(matches!(&e.preview, Some(Ok(_))), "{:?}", e.preview);
    let _ = std::fs::remove_dir_all(&dir);
}
