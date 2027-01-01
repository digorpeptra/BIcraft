//! Test-only: every page of a report drawn by the judge of the tests and by the plan by blocks
//! (docs/dev/engine.md, "Counts, pages and entries"), as it opens and after what a reader and an author do to it, and
//! compared: values, order, formats, colours, bars, totals, errors.
//!
//! Not a crate: a test module includes this file with a `#[path]` attribute (as
//! [`tempdir.rs`](tempdir.rs)) and calls [`compare`]; its parent has `Session` and `tempdir` in scope.
//!
//! Who answers is told to a process by `BICRAFT_JUDGE`, for a visual is evaluated on several threads: the test runs
//! itself twice, a process for each engine, each writing what it shows ([`Walk`]); the first process reads
//! both. What is compared is each visual of the snapshot, whole: all that the app, the browser and the
//! renderer draw it from.
//!
//! Each gesture is done on the first visual it suits of three pages of a report; `BICRAFT_BOTH=all` does it
//! on every visual of every page (the nightly run). `BICRAFT_BOTH_CASE` keeps the reports whose name contains it,
//! `BICRAFT_BOTH_SHOW` prints that many differences and what was refused, and `BICRAFT_BOTH_KEEP` names a folder that
//! each report is written to, as `{model, report}`, to be asked again.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{Map, Value, json};

use super::Session;
use super::tempdir::TempDir;

/// Where a process of one engine writes what it shows.
const OUT: &str = "BICRAFT_BOTH_OUT";
/// What a visual says that took more than its time.
const STOPPED: &str = "longer than the preview allows";

/// Opens a report; the folder is empty, and there as long as the session is.
pub type Open = Box<dyn Fn(&Path) -> Result<Session, String> + Send + Sync>;

/// A report to draw.
pub struct Case {
    pub name: String,
    pub open: Open,
    /// Its tables are typed in: saved as a project and as a PBIX, opened again and refreshed too.
    pub saved: bool,
    /// Drawn as it opens and no more.
    pub still: bool,
}

impl Case {
    pub fn new(
        name: impl Into<String>,
        open: impl Fn(&Path) -> Result<Session, String> + Send + Sync + 'static,
    ) -> Case {
        Case {
            name: name.into(),
            open: Box::new(open),
            saved: false,
            still: false,
        }
    }

    pub fn still(mut self) -> Case {
        self.still = true;
        self
    }

    pub fn saved(mut self) -> Case {
        self.saved = true;
        self
    }
}

/// Whether every gesture is done on every visual.
pub fn all() -> bool {
    std::env::var("BICRAFT_BOTH").is_ok_and(|v| v == "all")
}

/// A command of a session, its error with its name.
pub fn run(s: &mut Session, id: &str, p: &Value) -> Result<Value, String> {
    s.execute(id, p).map_err(|e| format!("{id}: {e}"))
}

/// What was drawn and compared.
#[derive(Debug, Default)]
pub struct Tally {
    pub reports: usize,
    pub pages: usize,
    pub visuals: usize,
    /// Gestures done, by kind.
    pub gestures: BTreeMap<String, usize>,
    /// Visuals compared, as opened and after each gesture.
    pub compared: usize,
    /// Those that hold rows.
    pub with_rows: usize,
    /// What they hold beside their rows: totals, subtotals, colours of cells…
    pub held: BTreeMap<String, usize>,
    /// Visuals after a gesture taken from rows that one engine alone had.
    pub apart: usize,
    /// Rows of a source the visuals tell of, by the judge and by the plan.
    pub read: [u64; 2],
    /// Those told apart by the last digits of a number alone.
    pub last_digits: usize,
    /// Visuals stopped by their time, by the judge, else by the plan alone.
    pub stopped: [usize; 2],
    /// Visuals the judge gave up and the plan answers, by what the judge says.
    pub plan_alone: BTreeMap<String, usize>,
    /// Gestures refused and visuals without data, the same way by both, by what is said.
    pub refused: BTreeMap<String, usize>,
    pub differences: Vec<String>,
}

impl std::fmt::Display for Tally {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let gestures: usize = self.gestures.values().sum();
        write!(
            f,
            "{} reports, {} pages, {} visuals, {gestures} gestures {:?}; {} visuals compared, {} with rows, \
             {} apart by their last digits, {:?} stopped by their time, {} answered by the plan alone, {} different",
            self.reports,
            self.pages,
            self.visuals,
            self.gestures,
            self.compared,
            self.with_rows,
            self.last_digits,
            self.stopped,
            self.plan_alone.values().sum::<usize>(),
            self.differences.len()
        )
    }
}

/// Draws the reports by both engines. `test` is the full name of the test that calls this: in the
/// processes of the engines it draws, writes and answers `None`.
pub fn compare(test: &str, cases: &[Case]) -> Option<Tally> {
    let only = std::env::var("BICRAFT_BOTH_CASE").unwrap_or_default();
    let cases: Vec<&Case> = cases.iter().filter(|c| c.name.contains(&only)).collect();
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    if let Some(out) = std::env::var_os(OUT) {
        // (two processes: four threads, as .config/nextest.toml counts them, but at night)
        let most = if all() { cores } else { 2 };
        draw(&cases, Path::new(&out), (cores / 2).clamp(1, most));
        return None;
    }
    let dir = TempDir::new("both-engines");
    let made: Vec<_> = ["judge", "plan"]
        .into_iter()
        .map(|by| {
            let out = dir.join(by);
            std::fs::create_dir(&out).unwrap();
            let log = std::fs::File::create(dir.join(format!("{by}.log"))).unwrap();
            let child = Command::new(std::env::current_exe().unwrap())
                .args([test, "--exact", "--nocapture"])
                .env(OUT, &out)
                .env("BICRAFT_JUDGE", if by == "judge" { "1" } else { "0" })
                // (stopped by its time, the judge may show rows in another order, or fewer formats)
                .env("BICRAFT_VISUAL_SECONDS", "60")
                .stdin(Stdio::null())
                .stdout(log.try_clone().unwrap())
                .stderr(log)
                .spawn()
                .unwrap();
            (by, out, child)
        })
        .collect();
    let show = std::env::var("BICRAFT_BOTH_SHOW")
        .ok()
        .and_then(|n| n.parse().ok());
    let mut drawn = Vec::new();
    for (by, out, mut child) in made {
        let ended = child.wait().unwrap();
        let log = std::fs::read_to_string(dir.join(format!("{by}.log"))).unwrap_or_default();
        assert!(ended.success(), "by the {by}: {ended}\n{log}");
        if show.is_some() {
            println!("by the {by}\n{log}");
        }
        drawn.push(out);
    }
    let mut tally = Tally::default();
    for (i, case) in cases.iter().enumerate() {
        let read = |out: &Path| {
            let text = std::fs::read_to_string(out.join(format!("{i}.jsonl")));
            text.unwrap_or_else(|e| panic!("{}: nothing was drawn: {e}", case.name))
        };
        tally.reports += 1;
        tally.add(&case.name, &read(&drawn[0]), &read(&drawn[1]));
    }
    println!("{test}: {tally}");
    if show.is_some() {
        println!(
            "held: {:?}\nrows read from a source: {:?}\nthe plan alone: {:#?}\nthe same refusals: {:#?}",
            tally.held, tally.read, tally.plan_alone, tally.refused
        );
    }
    for d in tally.differences.iter().take(show.unwrap_or(40)) {
        println!("{d}");
    }
    Some(tally)
}

impl Tally {
    fn add(&mut self, case: &str, by_judge: &str, by_blocks: &str) {
        let (mut a, mut b) = (lines(by_judge), lines(by_blocks));
        // how each asks a source is its own matter, how much it reads is told
        for (i, shown) in [&mut a, &mut b].into_iter().enumerate() {
            for v in shown.values_mut() {
                let data = v.get_mut("data").and_then(Value::as_object_mut);
                let how = data.and_then(|d| d.remove("direct_query"));
                let read = how.iter().flat_map(|h| list(&h["tables"]));
                self.read[i] += read.filter_map(|t| t["rows"].as_u64()).sum::<u64>();
            }
        }
        // what is done to a visual is taken from its rows: not the same things where one engine has none
        let empty = |v: &Value| v["data"]["rows"].is_null();
        let mut opened = a
            .iter()
            .filter(|(at, _)| at.contains("opened |") || at.contains("again |"));
        let parted = opened.any(|(at, v)| b.get(at).is_some_and(|w| empty(v) && !empty(w)));
        for (at, one) in &a {
            if at == "measures" {
                continue;
            }
            if let Some(kind) = at.strip_prefix("gesture ") {
                *self
                    .gestures
                    .entry(kind.split(' ').next().unwrap_or_default().to_string())
                    .or_default() += 1;
                continue;
            }
            // (not the same gesture: what it shows is not compared)
            let done = format!("gesture {}", at.split(" | ").next().unwrap_or_default());
            if parted && a.get(&done) != b.get(&done) {
                self.apart += 1;
                continue;
            }
            self.compared += 1;
            self.with_rows += usize::from(one["data"]["rows"].as_array().is_some_and(|r| !r.is_empty()));
            for (k, v) in one["data"].as_object().into_iter().flatten() {
                if v.is_object() || v.as_array().is_some_and(|l| !l.is_empty()) {
                    *self.held.entry(k.clone()).or_default() += 1;
                }
            }
            if at.starts_with("opened |") {
                self.visuals += 1;
                self.pages += usize::from(at.ends_with("| v0"));
            }
            let Some(other) = b.get(at) else {
                if parted {
                    continue;
                }
                self.differences
                    .push(format!("{case} | {at}: only the judge got there"));
                continue;
            };
            // (what the time a visual may take stopped is no answer)
            if let Some(i) = [one, other].iter().position(|v| v.to_string().contains(STOPPED)) {
                self.stopped[i] += 1;
                continue;
            }
            if one == other {
                let why = match (&one["error"], &one["data"]["reason"]) {
                    (Value::String(e), _) => format!("{}: {e}", at.split(' ').next().unwrap_or_default()),
                    (_, Value::String(e)) => format!("{}: {e}", text(&one["data"]["status"])),
                    _ => continue,
                };
                *self.refused.entry(why).or_default() += 1;
                continue;
            }
            // (a source that may not be read: which of its tables is met first is no matter)
            let closed = |v: &Value| text(&v["data"]["reason"]).starts_with("not evaluated: DirectQuery");
            if closed(one) && closed(other) {
                *self
                    .refused
                    .entry("not evaluated: DirectQuery".into())
                    .or_default() += 1;
                continue;
            }
            // (the plan answers what the judge gave up)
            let left = [
                "reason",
                "formatting_ignored_reason",
                "subtotals_reason",
                "totals_reason",
            ];
            let mut left = left.into_iter().filter(|k| one["data"][*k].is_string());
            if other["data"]["status"] == "ok"
                && let Some(k) = left.find(|k| other["data"][*k].is_null())
            {
                *self
                    .plan_alone
                    .entry(text(&one["data"][k]).to_string())
                    .or_default() += 1;
                continue;
            }
            // (nor the formats that its time stops, nor a measure bound outside the visual's fields)
            let gave_up = |v: &Value, w: &Value| !v.is_null() && w.is_null();
            if gave_up(&one["data"]["cut_short"], &other["data"]["cut_short"])
                || gave_up(&one["preview_reason"], &other["preview_reason"])
            {
                let why = [&one["preview_reason"], &one["data"]["cut_short"]].map(Value::to_string);
                *self.plan_alone.entry(why.concat()).or_default() += 1;
                continue;
            }
            // (nor does it draw the small lines of a total past its caps)
            let other = &lines_of(one, other);
            if one == other {
                *self.plan_alone.entry("small lines of totals".into()).or_default() += 1;
                continue;
            }
            let first = [
                "error",
                "reason",
                "formatting_ignored_reason",
                "filters_ignored_reason",
                "subtotals_reason",
            ]
            .into_iter()
            .find_map(|k| apart(&format!("/data/{k}"), &one["data"][k], &other["data"][k], 0.0));
            let first = first.or_else(|| apart("", one, other, size(one).max(size(other))));
            match first.map(|d| format!("{d}{}", asked(one, &a["measures"]))) {
                Some(d) => self
                    .differences
                    .push(format!("{case} | {at} | {}{d}", one["type"])),
                None => self.last_digits += 1,
            }
        }
        for at in b.keys().filter(|at| !parted && !a.contains_key(*at)) {
            self.differences
                .push(format!("{case} | {at}: only the plan got there"));
        }
    }
}

/// `other` without the sparklines that `one` left blank.
fn lines_of(one: &Value, other: &Value) -> Value {
    match (one, other) {
        (Value::Null, Value::Object(o)) if o.contains_key("sparkline") => Value::Null,
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            x.iter().zip(y).map(|(x, y)| lines_of(x, y)).collect()
        }
        (Value::Object(x), Value::Object(y)) => {
            let of = |(k, y): (&String, &Value)| (k.clone(), x.get(k).map_or(y.clone(), |x| lines_of(x, y)));
            let mut made: Map<String, Value> = y.iter().map(of).collect();
            // (the column of sparklines says why it is blank)
            let why = x
                .get("reason")
                .filter(|_| y.get("kind").is_some_and(|k| k == "sparkline"));
            if let Some(why) = why {
                made.insert("reason".into(), why.clone());
            }
            Value::Object(made)
        }
        _ => other.clone(),
    }
}

/// What one engine wrote, by place.
fn lines(text: &str) -> BTreeMap<String, Value> {
    let lines = text.lines().map(|l| serde_json::from_str::<Value>(l).unwrap());
    lines
        .map(|l| (l["at"].as_str().unwrap().to_string(), l["shown"].clone()))
        .collect()
}

/// What a visual shows: its fields, its sort, and the measures among them.
fn asked(visual: &Value, measures: &Value) -> String {
    let mut out = format!("\n    fields {}", visual["fields"].as_array().map_or(0, Vec::len));
    for f in list(&visual["fields"]) {
        let _ = write!(out, "; {} {}", text(&f["role"]), text(&f["text"]));
        if let Some(e) = measures[text(&f["name"])]
            .as_str()
            .filter(|_| f["kind"] == "measure")
        {
            let _ = write!(out, " = {e}");
        }
    }
    for k in ["sort", "filters"].into_iter().filter(|k| !visual[*k].is_null()) {
        let said: String = visual[k].to_string().chars().take(600).collect();
        let _ = write!(out, "\n    {k} {said}");
    }
    out
}

/// The largest number in `v`.
fn size(v: &Value) -> f64 {
    match v {
        Value::Array(l) => l.iter().map(size).fold(0.0, f64::max),
        Value::Object(o) => o.values().map(size).fold(0.0, f64::max),
        _ => v.as_f64().map_or(0.0, f64::abs),
    }
}

/// The first place where two answers differ by more than the last digits of a sum of doubles.
fn apart(at: &str, a: &Value, b: &Value, size: f64) -> Option<String> {
    let short = |v: &Value| v.to_string().chars().take(300).collect::<String>();
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if x != y => {
            // (whole numbers have no last digits)
            let whole = x.as_i64().is_some() && y.as_i64().is_some();
            let (p, q) = (x.as_f64()?, y.as_f64()?);
            let near = (p - q).abs() <= 1e-12 * p.abs().max(q.abs()) + 1e-15 * size;
            (whole || !near).then(|| format!("{at}: judge {x}, plan {y}"))
        }
        (Value::Array(x), Value::Array(y)) => {
            let first =
                (0..x.len().min(y.len())).find_map(|i| apart(&format!("{at}/{i}"), &x[i], &y[i], size));
            first.or_else(|| {
                let i = x.len().min(y.len());
                (x.len() != y.len()).then(|| {
                    let more = if x.len() > i { &x[i] } else { &y[i] };
                    format!(
                        "{at}: judge {} items, plan {}, the first more {}",
                        x.len(),
                        y.len(),
                        short(more)
                    )
                })
            })
        }
        (Value::Object(x), Value::Object(y)) => {
            let null = Value::Null;
            let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
            keys.sort_unstable();
            keys.dedup();
            keys.into_iter().find_map(|k| {
                let (p, q) = (x.get(k).unwrap_or(&null), y.get(k).unwrap_or(&null));
                apart(&format!("{at}/{k}"), p, q, size)
            })
        }
        _ if a == b => None,
        _ => Some(format!("{at}: judge {}, plan {}", short(a), short(b))),
    }
}

/// Draws the reports with the engine of this process, `threads` at a time.
fn draw(cases: &[&Case], out: &Path, threads: usize) {
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some((i, case)) = {
            let i = next.fetch_add(1, Ordering::Relaxed);
            cases.get(i).map(|c| (i, c))
        } {
            let dir = TempDir::new("both-report");
            let began = std::time::Instant::now();
            let mut walk = Walk::default();
            let drawn =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| walk.case(case, dir.path())));
            match drawn {
                Ok(Ok(())) => {}
                Ok(Err(e)) => walk.tell("stopped", json!({"error": e})),
                Err(_) => walk.tell("stopped", json!({"error": "a panic"})),
            }
            std::fs::write(out.join(format!("{i}.jsonl")), walk.lines).unwrap();
            println!("{}: {:.1} s", case.name, began.elapsed().as_secs_f64());
        }
    };
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(work);
        }
    });
}

/// Without what is each process's own: the names BIcraft draws at random for pages, visuals and bookmarks,
/// and times.
fn unnamed(v: &mut Value) {
    match v {
        // (alone, or a word of what is said)
        Value::String(s) => {
            let drawn = |w: &str| w.len() == 20 && w.bytes().all(|b| b.is_ascii_hexdigit());
            let words = |s: &str| s.split(|c: char| !c.is_ascii_alphanumeric()).any(drawn);
            if words(s) {
                let cut = s.split_inclusive(|c: char| !c.is_ascii_alphanumeric());
                *s = cut
                    .map(|w| {
                        let word = w.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
                        if drawn(word) {
                            w.replace(word, "#")
                        } else {
                            w.to_string()
                        }
                    })
                    .collect();
            }
        }
        Value::Array(l) => l.iter_mut().for_each(unnamed),
        Value::Object(o) => {
            // (how long a source took to answer)
            o.remove("ms");
            o.values_mut().for_each(unnamed);
        }
        _ => {}
    }
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// One report, drawn by one engine: a line for each visual shown.
#[derive(Default)]
struct Walk {
    lines: String,
}

impl Walk {
    fn tell(&mut self, at: &str, mut shown: Value) {
        unnamed(&mut shown);
        let _ = writeln!(self.lines, "{}", json!({"at": at, "shown": shown}));
    }

    fn case(&mut self, case: &Case, dir: &Path) -> Result<(), String> {
        let mut s = (case.open)(dir)?;
        if let Some(folder) = std::env::var_os("BICRAFT_BOTH_KEEP") {
            let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '-' };
            let name: String = case.name.chars().map(plain).collect();
            let held = json!({"model": s.model, "report": s.report}).to_string();
            std::fs::write(Path::new(&folder).join(format!("{name}.json")), held)
                .map_err(|e| e.to_string())?;
        }
        let tables = s.model.iter().flat_map(|m| &m.tables);
        let measures: BTreeMap<_, _> = tables
            .flat_map(|t| &t.measures)
            .map(|m| (&m.name, &m.expression))
            .collect();
        self.tell("measures", json!(measures));
        let pages = self.shown(&s, "opened", None);
        if case.still {
            return Ok(());
        }
        if !case.saved {
            return self.gestures(&mut s, &pages);
        }
        // what is typed in is read from its text; what a file stores, from its columns
        let saved = |name: &str| {
            let to = dir.join(name);
            std::fs::create_dir(&to).map(|()| to).map_err(|e| e.to_string())
        };
        let (project, file) = (saved("project")?, saved("file")?.join("T.pbix"));
        run(&mut s, "project.new", &json!({"dir": project, "name": "T"}))?;
        run(&mut s, "file.save_as", &json!({"path": file}))?;
        for (what, path) in [("project", project.join("T.pbip")), ("file", file)] {
            let mut s = Session::new();
            run(&mut s, "file.open", &json!({"path": path}))?;
            self.shown(&s, what, None);
            self.refreshed(&mut s, what);
            if what == "file" {
                let pages = self.shown(&s, "file again", None);
                self.gestures(&mut s, &pages)?;
            }
        }
        Ok(())
    }

    fn refreshed(&mut self, s: &mut Session, what: &str) {
        let done = run(s, "model.refresh", &json!({}));
        let at = format!("refresh {what}");
        match done {
            Ok(_) => {
                self.shown(s, &at, None);
                self.tell(&format!("gesture {at}"), Value::Null);
            }
            Err(e) => self.tell(&at, json!({"error": e})),
        }
    }

    /// Writes the visuals shown, those of `page` alone when given, and gives the pages.
    fn shown(&mut self, s: &Session, what: &str, page: Option<&str>) -> Vec<Value> {
        let limits = super::SnapshotLimits {
            data_budget_ms: 600_000,
            // (the page of a tooltip is not the one shown)
            shown_page_only: page.is_some() && !what.ends_with("tooltip"),
            validate: false,
            ..super::SnapshotLimits::default()
        };
        let snap = s.snapshot_with(&limits);
        let mut pages: Vec<Value> = list(&snap["report"]["pages"]).cloned().collect();
        // (a project gives its visuals in the order of their names, drawn at random: by their place here)
        for visuals in pages.iter_mut().filter_map(|p| p["visuals"].as_array_mut()) {
            let of = |v: &Value, k: &str| v[k].as_f64().unwrap_or(0.0);
            visuals.sort_by(|a, b| {
                let by = |k: &str| of(a, k).total_cmp(&of(b, k));
                let place = by("y")
                    .then(by("x"))
                    .then(by("z"))
                    .then(by("height"))
                    .then(by("width"));
                place.then_with(|| text(&a["type"]).cmp(text(&b["type"])))
            });
        }
        for (p, of) in pages.iter().enumerate() {
            if page.is_some_and(|n| of["name"] != n) {
                continue;
            }
            for (v, visual) in list(&of["visuals"]).enumerate() {
                self.tell(&format!("{what} | p{p} | v{v}"), visual.clone());
            }
        }
        pages
    }

    /// Does `steps` as a reader, writes the page `page` as it then is, and undoes them.
    fn reader(&mut self, s: &mut Session, what: &str, page: &str, steps: &[Value]) {
        let first = json!({"action": "page", "page": page});
        let done = std::iter::once(&first).chain(steps).try_for_each(|p| {
            let r = run(s, "view.interact", p)?;
            // (a window of rows and the records of a point are answers, not a state)
            for k in ["rows", "records"].into_iter().filter(|k| !r[*k].is_null()) {
                self.tell(&format!("{what} | {k}"), r[k].clone());
            }
            Ok::<(), String>(())
        });
        self.ended(s, what, page, done.map(|()| json!(steps)));
        let _ = run(s, "view.interact", &json!({"action": "reset"}));
    }

    fn ended(&mut self, s: &mut Session, what: &str, page: &str, done: Result<Value, String>) {
        let steps = match done {
            Ok(steps) => steps,
            Err(e) => return self.tell(what, json!({"error": e})),
        };
        // a drill-through and a bookmark lead to another page, a tooltip shows one more
        let state = run(s, "view.interactions", &json!({})).unwrap_or_default();
        self.shown(s, what, Some(state["page"].as_str().unwrap_or(page)));
        if let Some(tip) = state["tooltip"]["target"].as_str() {
            self.shown(s, &format!("{what} | tooltip"), Some(tip));
        }
        self.tell(&format!("gesture {what}"), steps);
    }

    /// Does `steps` as an author, writes the page `page` as it then is, and undoes them.
    fn author(&mut self, s: &mut Session, what: &str, page: &str, steps: &[(&str, Value)]) {
        let mut undone = 0;
        let done = steps.iter().try_for_each(|(id, p)| {
            let r = run(s, id, p)?;
            // (what changed nothing leaves nothing to undo)
            undone += usize::from(*id != "view.interact" && r["changed"] != false && r["changed"] != 0);
            Ok::<(), String>(())
        });
        let _ = run(s, "view.interact", &json!({"action": "page", "page": page}));
        self.ended(s, what, page, done.map(|()| json!(steps)));
        let _ = run(s, "view.interact", &json!({"action": "reset"}));
        for _ in 0..undone {
            let _ = run(s, "edit.undo", &json!({}));
        }
    }

    fn gestures(&mut self, s: &mut Session, pages: &[Value]) -> Result<(), String> {
        let most = if all() { usize::MAX } else { 1 };
        // (the gate takes three pages of a report)
        let one_in = if all() { 1 } else { pages.len().div_ceil(3).max(1) };
        for (p, page) in pages.iter().enumerate().step_by(one_in) {
            let name = text(&page["name"]);
            let visuals: Vec<Seen> = list(&page["visuals"]).enumerate().filter_map(Seen::of).collect();
            let (slicers, others): (Vec<&Seen>, Vec<&Seen>) = visuals.iter().partition(|v| v.slicer);
            for v in slicers.iter().take(most) {
                for (what, step) in v.slicer_steps(name) {
                    self.reader(s, &format!("slicer {what} p{p} v{}", v.at), name, &[step]);
                }
            }
            let grouped = || others.iter().filter(|v| !v.points.is_empty());
            for v in grouped().take(most) {
                let of = format!("p{p} v{}", v.at);
                for (what, steps) in v.reader_steps(name) {
                    self.reader(s, &format!("{what} {of}"), name, &steps);
                }
            }
            for v in others.iter().filter(|v| v.levels > 1).take(most) {
                let drills = v.drills(name);
                for (what, steps) in &drills {
                    self.reader(s, &format!("drill {what} p{p} v{}", v.at), name, steps);
                }
                // the last of them kept in the report: what an author's file then shows
                for (what, steps) in drills.iter().rev().take(if all() { usize::MAX } else { 1 }) {
                    let keep = ("view.keep_drill", json!({"page": name, "visual": v.name}));
                    let held = steps.iter().map(|p| ("view.interact", p.clone()));
                    let steps: Vec<_> = held.chain([keep]).collect();
                    self.author(s, &format!("kept {what} p{p} v{}", v.at), name, &steps);
                }
            }
            for v in others.iter() {
                for (what, steps) in v.inside(name) {
                    self.reader(s, &format!("inside {what} p{p} v{}", v.at), name, &steps);
                }
            }
            self.buttons(s, (p, page), &visuals);
            for v in others.iter().take(most.saturating_mul(2)) {
                for (i, f) in v.fields.iter().enumerate() {
                    let sort = json!({"action": "sort", "page": name, "visual": v.name, "field": f,
                        "direction": if i % 2 == 0 { "desc" } else { "asc" }});
                    self.reader(s, &format!("sort {i} p{p} v{}", v.at), name, &[sort]);
                }
            }
            self.authors(s, p, name, &visuals, most);
        }
        self.bookmarks(s, pages);
        Ok(())
    }

    /// Presses the buttons of a page, once a slicer has a choice or a point is clicked, where there is one.
    fn buttons(&mut self, s: &mut Session, (p, page): (usize, &Value), visuals: &[Seen]) {
        let name = text(&page["name"]);
        let chosen = visuals.iter().filter(|v| v.slicer).find_map(|v| {
            let (_, step) = v.slicer_steps(name).into_iter().next()?;
            Some(step)
        });
        let clicked = visuals.iter().find(|v| !v.slicer && !v.points.is_empty());
        let clicked = clicked.map(|v| v.select(name, &v.points[0], false));
        let buttons = list(&page["visuals"]).enumerate();
        for (i, b) in buttons.filter(|(_, b)| b["interaction"]["button"].is_object()) {
            let before = match text(&b["interaction"]["button"]["kind"]) {
                "Drillthrough" => &clicked,
                _ => &chosen,
            };
            let press = json!({"action": "button", "page": name, "visual": b["name"]});
            let steps: Vec<Value> = before.iter().cloned().chain([press]).collect();
            self.reader(s, &format!("button p{p} v{i}"), name, &steps);
        }
    }

    /// What an author does to a page: filters, roles, a measure edited.
    fn authors(&mut self, s: &mut Session, p: usize, page: &str, visuals: &[Seen], most: usize) {
        let mut members: Vec<(&str, &str, &Value)> = Vec::new();
        for (table, field, v) in visuals.iter().flat_map(|v| &v.members) {
            if !members.iter().any(|m| m.1 == field) {
                members.push((table, field, v));
            }
        }
        for (i, (table, field, v)) in members.iter().take(most.saturating_mul(2)).enumerate() {
            let kept = json!({"page": page, "field": field, "in": [v]});
            let left = json!({"page": page, "field": field, "not_in": [v]});
            self.author(s, &format!("filter in {i} p{p}"), page, &[("page.filter", kept)]);
            self.author(
                s,
                &format!("filter not_in {i} p{p}"),
                page,
                &[("page.filter", left)],
            );
            let Some(said) = said(v) else { continue };
            for (what, op) in [("one", "="), ("others", "<>")] {
                let steps = [
                    ("role.add", json!({"name": "Both engines"})),
                    (
                        "role.set_filter",
                        json!({"role": "Both engines", "table": table, "filter_expression": format!("{} {op} {said}", dax(field))}),
                    ),
                    (
                        "view.interact",
                        json!({"action": "view_as", "roles": ["Both engines"]}),
                    ),
                ];
                self.author(s, &format!("role {what} {i} p{p}"), page, &steps);
            }
        }
        let roles = s
            .model
            .as_ref()
            .map(|m| m.roles.iter().map(|r| r.name.clone()).collect::<Vec<_>>());
        for (i, role) in roles.unwrap_or_default().iter().enumerate() {
            let steps = json!({"action": "view_as", "roles": [role], "user": "ana@contoso.test"});
            self.reader(s, &format!("role own{i} p{p}"), page, &[steps]);
        }
        let mut measures: Vec<&str> = visuals
            .iter()
            .flat_map(|v| &v.measures)
            .map(String::as_str)
            .collect();
        measures.sort_unstable();
        measures.dedup();
        for (i, name) in measures.iter().take(most.saturating_mul(2)).enumerate() {
            let Ok(now) = run(s, "measure.get", &json!({"name": name})) else {
                continue;
            };
            let Some(now) = now["expression"]
                .as_str()
                .or(now["measure"]["expression"].as_str())
            else {
                continue;
            };
            let mut edits = vec![("half", format!("DIVIDE(\n{now}\n, 2)"))];
            if let Some((table, _, _)) = members.first() {
                let table = table.replace('\'', "''");
                edits.push((
                    "share",
                    format!(
                        "VAR a = (\n{now}\n) RETURN DIVIDE(a, CALCULATE(\n{now}\n, ALLSELECTED('{table}')))"
                    ),
                ));
            }
            for (what, expression) in edits {
                let set = json!({"name": name, "expression": expression});
                self.author(
                    s,
                    &format!("measure {what} {i} p{p}"),
                    page,
                    &[("measure.set", set)],
                );
            }
        }
    }

    /// The bookmarks the report has, and one made of a selection.
    fn bookmarks(&mut self, s: &mut Session, pages: &[Value]) {
        let own = run(s, "bookmark.list", &json!({})).unwrap_or_default();
        let named = list(&own["bookmarks"]).filter_map(|b| b["name"].as_str());
        for (i, b) in named.enumerate() {
            let step = json!({"action": "bookmark", "bookmark": b});
            // (the page it leads to is the one shown)
            let first = pages.first().map_or("", |p| text(&p["name"])).to_string();
            self.reader(s, &format!("bookmark own{i}"), &first, &[step]);
        }
        let of = pages.iter().enumerate().find_map(|(p, page)| {
            let v = list(&page["visuals"]).enumerate().filter_map(Seen::of);
            let v = v.into_iter().find(|v| !v.points.is_empty() && !v.slicer)?;
            Some((p, text(&page["name"]).to_string(), v))
        });
        let Some((p, page, v)) = of else { return };
        let _ = run(s, "view.interact", &json!({"action": "page", "page": page}));
        let _ = run(s, "view.interact", &v.select(&page, &v.points[0], false));
        let made = run(s, "bookmark.capture", &json!({"display_name": "Both engines"}));
        let _ = run(s, "view.interact", &json!({"action": "reset"}));
        if made.is_ok() {
            let step = json!({"action": "bookmark", "bookmark": "Both engines"});
            self.reader(s, &format!("bookmark made p{p}"), &page, &[step]);
            let _ = run(s, "edit.undo", &json!({}));
        }
    }
}

/// `Table[Column]` as DAX has it.
fn dax(field: &str) -> String {
    match field.split_once('[') {
        Some((t, c)) => format!("'{}'[{c}", t.trim_matches('\'').replace('\'', "''")),
        None => field.to_string(),
    }
}

/// A text or a number as DAX has it.
fn said(v: &Value) -> Option<String> {
    match v {
        Value::String(t) if day(t).is_some() => day(t),
        Value::String(t) => Some(format!("\"{}\"", t.replace('"', "\"\""))),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// A day as the snapshot writes it, with or without its midnight, as DAX has it.
fn day(t: &str) -> Option<String> {
    let day = t.strip_suffix("T00:00:00").unwrap_or(t);
    let of: Vec<&str> = day.split('-').collect();
    let [y, m, d] = of[..] else { return None };
    let digits = |x: &str, n: usize| x.len() == n && x.bytes().all(|b| b.is_ascii_digit());
    (digits(y, 4) && digits(m, 2) && digits(d, 2)).then(|| format!("DATE({y}, {m}, {d})"))
}

/// A visual of a page as a reader sees it, and what can be done to it.
struct Seen {
    at: usize,
    name: String,
    kind: String,
    slicer: bool,
    domain: Value,
    mode: String,
    /// The members of its first rows, a middle one and the last: a grouping value for each column.
    points: Vec<Vec<Value>>,
    /// The columns it groups by: table, field, a member.
    members: Vec<(String, String, Value)>,
    /// The fields it can be sorted by.
    fields: Vec<String>,
    measures: Vec<String>,
    /// A number of its first value field in a middle row, with the field.
    value: Option<(String, Value)>,
    /// The levels of its axis, or of a matrix's rows.
    levels: usize,
    through: Vec<String>,
    /// A decomposition tree as it is drawn, and the columns of its data that a level can be opened by.
    tree: Option<(Value, Vec<usize>)>,
    influencers: bool,
}

impl Seen {
    fn of((at, v): (usize, &Value)) -> Option<Seen> {
        let fields: Vec<&Value> = list(&v["fields"]).collect();
        if fields.is_empty() {
            return None;
        }
        let rows: Vec<&Value> = list(&v["data"]["rows"]).collect();
        let columns: Vec<&Value> = list(&v["data"]["columns"]).collect();
        let groups: Vec<usize> = (0..columns.len())
            .filter(|c| columns[*c]["kind"] == "column")
            .collect();
        let point = |r: usize| -> Vec<Value> {
            let cell = |c: &usize| json!({"c": c, "v": rows[r][*c]});
            groups.iter().map(cell).collect()
        };
        let mut picked = vec![0, rows.len() / 2, rows.len().saturating_sub(1)];
        picked.dedup();
        let points = if rows.is_empty() || groups.is_empty() {
            Vec::new()
        } else {
            picked.iter().map(|r| point(*r)).collect()
        };
        let named = |f: &Value| text(&f["text"]).to_string();
        // the columns of the data come in the order of the fields when there are as many
        let mut members = Vec::new();
        for c in &groups {
            let f = fields.iter().find(|f| {
                f["kind"] == "column" && f["role"] == columns[*c]["role"] && f["name"] == columns[*c]["name"]
            });
            let v = rows.iter().map(|r| &r[*c]).find(|v| !v.is_null() && *v != "");
            if let (Some(f), Some(v)) = (f, v) {
                members.push((text(&f["table"]).to_string(), named(f), v.clone()));
            }
        }
        let value = (0..columns.len())
            .find(|c| columns[*c]["kind"] == "measure")
            .and_then(|c| {
                let v = &rows.get(rows.len() / 2)?[c];
                let f = fields
                    .iter()
                    .find(|f| f["kind"] == "measure" && f["role"] == columns[c]["role"])?;
                v.is_number().then(|| (named(f), v.clone()))
            });
        let level = |f: &&&Value| f["kind"] == "column" && (f["role"] == "Category" || f["role"] == "Rows");
        let through = list(&v["interaction"]["drillthrough"]).filter(|t| t["report"].is_null());
        Some(Seen {
            at,
            name: text(&v["name"]).to_string(),
            kind: text(&v["type"]).to_string(),
            slicer: v["slicer"].is_object(),
            domain: v["slicer"]["domain"].clone(),
            mode: text(&v["slicer"]["mode"]).to_string(),
            points,
            members,
            fields: fields
                .iter()
                .map(|f| named(f))
                .filter(|t| t.ends_with([']', ')']))
                .take(4)
                .collect(),
            measures: fields
                .iter()
                .filter(|f| f["kind"] == "measure")
                .map(|f| text(&f["name"]).to_string())
                .collect(),
            value,
            levels: fields.iter().filter(level).count(),
            through: through.map(|t| text(&t["page"]).to_string()).collect(),
            tree: v["data"]["decomp"].is_object().then(|| {
                let opens = (0..columns.len()).filter(|c| columns[*c]["role"] == "ExplainBy");
                (v["data"]["decomp"].clone(), opens.collect())
            }),
            influencers: v["key_influencers"].is_object(),
        })
    }

    fn step(&self, page: &str, action: &str, more: &Value) -> Value {
        let mut p = json!({"action": action, "page": page, "visual": self.name});
        for (k, v) in more.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        p
    }

    fn select(&self, page: &str, point: &[Value], ctrl: bool) -> Value {
        self.step(page, "select", &json!({"point": point, "ctrl": ctrl}))
    }

    fn slicer_steps(&self, page: &str) -> Vec<(&'static str, Value)> {
        let mut values: Vec<&Value> = self
            .points
            .iter()
            .filter_map(|p| p.first())
            .map(|c| &c["v"])
            .collect();
        values.dedup();
        let mut out = Vec::new();
        if let Some(first) = values.first() {
            out.push(("one", self.step(page, "slicer_toggle", &json!({"value": first}))));
            out.push(("some", self.step(page, "slicer_set", &json!({"values": values}))));
            out.push((
                "others",
                self.step(page, "slicer_set", &json!({"values": [first], "inverted": true})),
            ));
        }
        let (from, to) = (&self.domain["min"], &self.domain["max"]);
        if from.is_number() || from.is_string() {
            let half = match (from.as_f64(), to.as_f64()) {
                (Some(a), Some(b)) => json!(a + (b - a) / 2.0),
                _ => values
                    .get(values.len() / 2)
                    .map_or(from.clone(), |v| (*v).clone()),
            };
            out.push((
                "from",
                self.step(page, "slicer_range", &json!({"from": half, "to": null})),
            ));
            out.push((
                "to",
                self.step(page, "slicer_range", &json!({"from": from, "to": half})),
            ));
        }
        if self.mode == "relative" {
            let last = json!({"range": "last", "duration": 3, "period": "months"});
            out.push(("relative", self.step(page, "slicer_relative", &last)));
        }
        out
    }

    fn reader_steps(&self, page: &str) -> Vec<(String, Vec<Value>)> {
        let (first, last) = (&self.points[0], &self.points[self.points.len() - 1]);
        let mut out = vec![
            ("click one".to_string(), vec![self.select(page, first, false)]),
            (
                "click two".into(),
                vec![self.select(page, first, false), self.select(page, last, true)],
            ),
            (
                "rows".into(),
                vec![self.step(page, "rows", &json!({"offset": 1, "limit": 50}))],
            ),
            (
                "records".into(),
                vec![self.step(page, "records", &json!({"point": first}))],
            ),
            (
                "tooltip".into(),
                vec![self.step(page, "tooltip", &json!({"point": first}))],
            ),
        ];
        for (i, target) in self.through.iter().enumerate() {
            let go = self.step(page, "drillthrough", &json!({"point": first, "target": target}));
            out.push((format!("through {i}"), vec![go]));
        }
        if let Some((_, field, v)) = self.members.first() {
            let kept = self.step(page, "filter", &json!({"field": field, "in": [v]}));
            out.push(("card in".into(), vec![kept]));
            if let Some((by, v)) = &self.value {
                let top = json!({"field": field, "top": 2, "by": by});
                out.push(("card top".into(), vec![self.step(page, "filter", &top)]));
                let least = json!({"field": by, "op": ">=", "value": v});
                out.push(("card value".into(), vec![self.step(page, "filter", &least)]));
            }
        }
        out
    }

    /// What a reader does inside a decomposition tree and beside key influencers.
    fn inside(&self, page: &str) -> Vec<(&'static str, Vec<Value>)> {
        let mut out = Vec::new();
        if self.influencers {
            let estimate = json!({"action": "key_influencers", "mode": "estimate"});
            let second = self.step(page, "key_influencers_select", &json!({"index": 1}));
            out.push(("influencers", vec![estimate.clone()]));
            out.push(("second influencer", vec![estimate, second]));
        }
        let Some((tree, opens)) = &self.tree else {
            return out;
        };
        let step = |action: &str, more: Value| self.step(page, action, &more);
        for (what, ai) in [("tree high", "high"), ("tree low", "low")] {
            out.push((what, vec![step("decomp_expand", json!({"level": 0, "ai": ai}))]));
        }
        let levels: Vec<&Value> = list(&tree["levels"]).collect();
        // (from the first level alone: its last member, opened by another field)
        let first = levels.first().map_or(opens.first().copied(), |l| {
            l["column"].as_u64().and_then(|c| usize::try_from(c).ok())
        });
        let Some(first) = first else { return out };
        let open = step("decomp_expand", json!({"level": 0, "column": first}));
        out.push(("tree open", vec![open.clone()]));
        let nodes = levels.first().map(|l| &l["nodes"]).and_then(Value::as_array);
        if let Some(member) = nodes.and_then(|n| n.last()).map(|n| &n[0]) {
            let path = step("decomp_path", json!({"level": 1, "value": member}));
            out.push(("tree member", vec![open.clone(), path]));
            if let Some(next) = opens.iter().find(|c| **c != first) {
                let more = json!({"level": 1, "value": member, "column": next});
                let deeper = vec![open.clone(), step("decomp_expand", more)];
                out.push(("tree two levels", deeper.clone()));
                let closed = step("decomp_collapse", json!({"level": 2}));
                out.push(("tree closed", deeper.into_iter().chain([closed]).collect()));
            }
        }
        let scrolled = step("decomp_scroll", json!({"level": 1, "start": 1}));
        out.push(("tree scrolled", vec![open, scrolled]));
        out
    }

    fn drills(&self, page: &str) -> Vec<(&'static str, Vec<Value>)> {
        let step = |action: &str, more: Value| self.step(page, action, &more);
        if self.kind == "pivotTable" {
            let member = self
                .points
                .first()
                .and_then(|p| p.first())
                .map_or(Value::Null, |c| c["v"].clone());
            let all = step("matrix_expand", json!({"all": true, "role": "Rows"}));
            return vec![
                (
                    "open one",
                    vec![step(
                        "matrix_expand",
                        json!({"path": [member.clone()], "role": "Rows"}),
                    )],
                ),
                ("open all", vec![all.clone()]),
                (
                    "close one",
                    vec![
                        all,
                        step("matrix_collapse", json!({"path": [member], "role": "Rows"})),
                    ],
                ),
                ("next", vec![step("drill_next", json!({"role": "Rows"}))]),
            ];
        }
        let mut out = vec![
            ("next", vec![step("drill_next", json!({}))]),
            ("expand", vec![step("drill_expand", json!({}))]),
            (
                "next then up",
                vec![step("drill_next", json!({})), step("drill_up", json!({}))],
            ),
        ];
        if let Some(p) = self.points.first() {
            out.push(("down", vec![step("drill_down", json!({"point": p}))]));
        }
        out
    }
}
