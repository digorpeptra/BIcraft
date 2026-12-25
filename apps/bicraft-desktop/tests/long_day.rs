//! The window left open for days, in the time of a test: from a seed, files are opened and closed,
//! pages turned, measures added, undone and saved, data read again from a source that comes and
//! goes, the theme, the language and the window's size changed, the computer put to sleep, a disk
//! that refuses a save, another program that writes the file. After each round every file is
//! closed, and what the process holds is compared with what it held after the first ones: threads,
//! open files, textures, what egui keeps, memory. No message is left, no edit is lost, and the
//! window asks for no frame once nobody touches it.
//!
//! A few rounds with the other tests; `BICRAFT_DAY_ROUNDS=200` runs more, `BICRAFT_DAY_ACTS` more
//! acts a round, and `BICRAFT_DAY_SEED=N` starts from the seed a failure printed. One test, in a
//! program of its own: another test's threads and files would be counted with it.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bicraft_desktop::App;
use bicraft_engine::Session;
use bicraft_ui::app::{Tab, Then};
use bicraft_ui::backstage::{Backstage, Page};
use bicraft_ui::theme::Brightness;
use egui_kittest::Harness;
use serde_json::{Value, json};

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
use tempdir::TempDir;

/// The longest wait for one result.
const WAIT: Duration = Duration::from_secs(180);
/// The files of the day.
const FILES: usize = 5;

fn number(var: &str, default: u64) -> u64 {
    bicraft_env::var(var)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// xorshift: the same day for the same seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n.max(1)
    }
}

/// A web server that gives a CSV file, or closes the door while it is `down`.
struct Web {
    port: u16,
    down: Arc<AtomicBool>,
}

fn web() -> Web {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let down = Arc::new(AtomicBool::new(false));
    let shut = Arc::clone(&down);
    std::thread::spawn(move || {
        for c in listener.incoming() {
            let Ok(mut c) = c else { continue };
            if shut.load(Ordering::SeqCst) {
                continue;
            }
            let mut asked = [0u8; 4096];
            let _ = c.read(&mut asked);
            let body = "Category,Amount\nWheels,150\nToys,5\nGames,20\n";
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: text/csv\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    Web { port, down }
}

/// Writes file `i` of the day: Sales from the web server, three pages of visuals.
fn make(dir: &Path, i: usize, port: u16) -> PathBuf {
    let mut s = Session::new();
    let sales = format!(
        "let t = Csv.Document(Web.Contents(\"http://127.0.0.1:{port}/{i}.csv\"), [Delimiter=\",\"]), \
         h = Table.PromoteHeaders(t), \
         c = Table.TransformColumnTypes(h, {{{{\"Category\", type text}}, {{\"Amount\", type number}}}}) in c"
    );
    // rows of its own, for the visuals to have something before any refresh
    let own = "#table({\"Region\", \"Qty\"}, List.Transform({1..500}, each {\"Region \" & Text.From(Number.Mod(_, 40)), _}))";
    for (id, p) in [
        ("model.new", json!({"name": format!("Day{i}")})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Category", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "table.add",
            json!({"name": "Own", "partition": {"source_type": "m", "expression": own}}),
        ),
        (
            "column.add",
            json!({"table": "Own", "name": "Region", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Own", "name": "Qty", "data_type": "int64"}),
        ),
        (
            "measure.add",
            json!({"table": "Own", "name": "Units", "expression": "SUM(Own[Qty])"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Two"})),
        ("page.add", json!({"display_name": "Three"})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let pages: Vec<String> = s
        .report
        .as_ref()
        .unwrap()
        .pages
        .iter()
        .map(|p| p.name.clone())
        .collect();
    let by = json!([{"role": "Category", "field": "Own[Region]"}, {"role": "Y", "field": "[Units]"}]);
    let list = json!([{"role": "Values", "field": "Own[Region]"}, {"role": "Values", "field": "[Units]"}]);
    for page in &pages {
        for (ty, x, fields) in [
            ("clusteredColumnChart", 20, by.clone()),
            ("tableEx", 440, list.clone()),
            ("slicer", 860, json!([{"role": "Values", "field": "Own[Region]"}])),
        ] {
            s.execute(
                "visual.add",
                &json!({"page": page, "visual_type": ty, "x": x, "y": 20, "width": 400, "height": 600, "fields": fields}),
            )
            .unwrap_or_else(|e| panic!("{ty}: {e}"));
        }
    }
    let path = dir.join(format!("day{i}")).join(format!("day{i}.pbip"));
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    path
}

/// The measures of a file, as the day left them.
type Measures = BTreeSet<String>;

/// An open document: what it should hold, and what an undo and a redo would do to it.
struct Open {
    file: usize,
    now: Measures,
    done: Vec<Measures>,
    undone: Vec<Measures>,
}

/// What the process and the window hold with every file closed.
#[derive(Clone, Copy)]
struct Held {
    threads: usize,
    files: usize,
    textures: usize,
    egui: usize,
    mib: f64,
}

struct Day<'a> {
    h: Harness<'a, App>,
    rng: Rng,
    web: Web,
    paths: Vec<PathBuf>,
    /// The measures saved in each file.
    saved: Vec<Measures>,
    /// The documents open, in tab order.
    open: Vec<Open>,
    log: Vec<String>,
    counts: BTreeMap<&'static str, usize>,
    made: usize,
}

fn text<'v>(v: &'v Value, at: &str) -> &'v str {
    v.pointer(at).and_then(Value::as_str).unwrap_or("")
}

impl Day<'_> {
    fn said(&self) -> String {
        self.log[self.log.len().saturating_sub(12)..].join("; ")
    }

    fn until(&mut self, what: &str, done: impl Fn(&App) -> bool) {
        let end = Instant::now() + WAIT;
        loop {
            self.h.step();
            if done(self.h.state()) {
                return;
            }
            assert!(
                Instant::now() < end,
                "waiting for {what}: error {:?}, after {}",
                self.h.state().error,
                self.said()
            );
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Until every command is answered, the shown page's data is there and the page is drawn.
    fn settle(&mut self) {
        self.until("the window at rest", |a| {
            !a.opening()
                && a.calls_pending() == 0
                && a.loaded.as_ref().map_or(!a.has_doc(), |l| {
                    !bicraft_engine::watch::data_pending(&l.snap)
                        && (a.tab != Tab::Report
                            || a.backstage.is_some()
                            || a.shown.as_ref().is_some_and(|s| s.0.seq == l.seq))
                })
        });
    }

    fn send(&mut self, id: &'static str, params: Value) {
        let sent = self
            .h
            .state_mut()
            .run(bicraft_ui::actions::Call { id, params }, Then::Nothing);
        assert!(sent, "{id} was not sent, after {}", self.said());
        self.settle();
    }

    /// The measures of the document shown are those the day gave it.
    fn check(&self) {
        let a = self.h.state();
        let Some(open) = self.open.get(a.active_doc()) else {
            return;
        };
        let snap = &a.loaded.as_ref().unwrap().snap;
        let tables = snap.pointer("/model/tables").and_then(Value::as_array);
        let has: Measures = tables
            .into_iter()
            .flatten()
            .flat_map(|t| t["measures"].as_array().cloned().unwrap_or_default())
            .map(|m| text(&m, "/name").to_string())
            .filter(|n| n.starts_with("Day "))
            .collect();
        assert_eq!(has, open.now, "file {}, after {}", open.file, self.said());
    }

    fn no_error(&self) {
        assert_eq!(self.h.state().error, None, "after {}", self.said());
    }

    fn current(&mut self) -> Option<&mut Open> {
        let i = self.h.state().active_doc();
        self.open.get_mut(i)
    }

    fn open_file(&mut self, file: usize) {
        let path = self.paths[file].clone();
        self.h.state_mut().open_path(&path);
        self.settle();
        if !self.open.iter().any(|o| o.file == file) {
            self.open.push(Open {
                file,
                now: self.saved[file].clone(),
                done: Vec::new(),
                undone: Vec::new(),
            });
        }
        self.check();
        self.no_error();
    }

    /// Closes the document shown as its tab's cross does, without saving what is not.
    fn close(&mut self) {
        let i = self.h.state().active_doc();
        if self.current().is_some() {
            bicraft_ui::recovery::discard_current(self.h.state_mut());
            self.settle();
            self.h.state_mut().close_doc(i);
            self.open.remove(i);
            self.settle();
        }
    }

    fn save(&mut self) {
        self.send("file.save", json!({}));
        self.no_error();
        if let Some(o) = self.current() {
            let (file, now) = (o.file, o.now.clone());
            self.saved[file] = now;
        }
    }

    fn add_measure(&mut self) {
        self.made += 1;
        let name = format!("Day {}", self.made);
        self.send(
            "measure.add",
            json!({"table": "Own", "name": name, "expression": format!("[Units] + {}", self.made)}),
        );
        self.no_error();
        if let Some(o) = self.current() {
            o.done.push(o.now.clone());
            o.undone.clear();
            o.now.insert(name);
        }
        self.check();
    }

    fn undo(&mut self, back: bool) {
        let Some(o) = self.current() else { return };
        let (from, to) = if back {
            (&mut o.done, &mut o.undone)
        } else {
            (&mut o.undone, &mut o.done)
        };
        let Some(then) = from.pop() else { return };
        to.push(std::mem::replace(&mut o.now, then));
        self.send(if back { "edit.undo" } else { "edit.redo" }, json!({}));
        self.no_error();
        self.check();
    }

    /// The window's clock goes on by `secs` at once, as after the computer slept.
    fn sleep(&mut self, secs: f64) {
        let now = self.h.ctx.input(|i| i.time);
        self.h.input_mut().time = Some(now + secs);
        self.h.step();
        self.h.input_mut().time = None;
        self.settle();
    }

    fn act(&mut self) {
        let n = self.rng.below(100);
        let some = !self.open.is_empty();
        let what = match n {
            _ if !some => "open",
            0..=11 => "open",
            12..=18 => "close",
            19..=26 => "tab",
            27..=38 => "page",
            39..=50 => "measure",
            51..=58 => "undo",
            59..=62 => "redo",
            63..=67 => "save",
            68..=71 => "refresh",
            72..=73 => "source down",
            74..=77 => "theme",
            78..=80 => "language",
            81..=84 => "size",
            85..=86 => "sleep",
            87..=88 => "disk",
            89..=90 => "other program",
            91..=94 => "view",
            _ => "dialogs",
        };
        self.log.push(what.to_string());
        *self.counts.entry(what).or_default() += 1;
        match what {
            "open" => {
                let f = self.rng.below(FILES as u64) as usize;
                self.open_file(f);
            }
            "close" => self.close(),
            "tab" => {
                let i = self.rng.below(self.open.len() as u64) as usize;
                self.h.state_mut().switch_doc(i);
                self.settle();
                self.check();
            }
            "page" => {
                let pages = self.h.state().page_names();
                let p = pages[self.rng.below(pages.len() as u64) as usize].0.clone();
                self.h.state_mut().show_tab(Tab::Report);
                self.h
                    .state_mut()
                    .interact(json!({"action": "page", "page": p.clone()}));
                self.until("the page", |a| {
                    a.page_names().get(a.active_page()).is_some_and(|x| x.0 == p)
                });
                self.settle();
            }
            "measure" => self.add_measure(),
            "undo" => self.undo(true),
            "redo" => self.undo(false),
            "save" => self.save(),
            "refresh" => {
                self.send(
                    "model.refresh",
                    json!({"tables": ["Sales"], "allow_connectors": ["web"]}),
                );
                self.no_error();
                self.check();
            }
            "source down" => {
                self.web.down.store(true, Ordering::SeqCst);
                let p = json!({"tables": ["Sales"], "allow_connectors": ["web"]});
                self.send("model.refresh", p.clone());
                assert!(self.h.state().error.is_some(), "the refresh was not refused");
                self.web.down.store(false, Ordering::SeqCst);
                self.send("model.refresh", p);
                self.no_error();
                self.check();
            }
            "theme" => {
                let b = [Brightness::Light, Brightness::Dark, Brightness::HighContrast];
                let b = b[self.rng.below(3) as usize];
                self.h.state_mut().set_theme(b);
                self.settle();
            }
            "language" => {
                let l = ["en-US", "fr-FR", "de-DE", "ar-SA"][self.rng.below(4) as usize];
                self.h.state_mut().set_language(l);
                self.settle();
            }
            "size" => {
                let (w, h) = (700 + self.rng.below(1200), 500 + self.rng.below(600));
                self.h.set_size(egui::vec2(w as f32, h as f32));
                self.settle();
            }
            "sleep" => self.sleep(8.0 * 3600.0),
            "disk" => {
                self.add_measure();
                let file = self.current().map_or(0, |o| o.file);
                // where a save prepares its files: it cannot
                let staging = self.paths[file].with_file_name(".bicraft-save");
                std::fs::write(&staging, "in the way").unwrap();
                self.send("file.save", json!({}));
                assert!(self.h.state().error.is_some(), "the save was not refused");
                self.check();
                std::fs::remove_file(&staging).unwrap();
                self.save();
                self.check();
            }
            "other program" => {
                self.save();
                self.made += 1;
                let name = format!("Day {}", self.made);
                let file = self.current().map_or(0, |o| o.file);
                let mut s = Session::new();
                s.execute("file.open", &json!({"path": self.paths[file]}))
                    .unwrap();
                s.execute(
                    "measure.add",
                    &json!({"table": "Own", "name": name, "expression": "1"}),
                )
                .unwrap();
                s.execute("file.save", &json!({})).unwrap();
                let quoted = format!("\"{name}\"");
                self.until("the other program's measure", |a| {
                    a.loaded
                        .as_ref()
                        .is_some_and(|l| l.snap.to_string().contains(&quoted))
                });
                self.settle();
                if let Some(o) = self.current() {
                    o.now.insert(name);
                    o.done.clear();
                    o.undone.clear();
                    let now = o.now.clone();
                    self.saved[file] = now;
                }
                self.no_error();
                self.check();
            }
            "view" => {
                let v = [Tab::Report, Tab::Data, Tab::Model, Tab::Query, Tab::Tmdl];
                let v = v[self.rng.below(5) as usize];
                self.h.state_mut().show_tab(v);
                self.settle();
            }
            _ => {
                let p = [Page::Home, Page::Open, Page::Info, Page::Export, Page::Options];
                let p = p[self.rng.below(5) as usize];
                self.h.state_mut().backstage = Some(Backstage::new(p));
                self.settle();
                self.h.state_mut().backstage = None;
                bicraft_ui::palette::toggle(self.h.state_mut());
                self.settle();
                self.h.state_mut().palette = None;
                self.settle();
            }
        }
    }

    /// Every open file without the day's measures, saved and closed, the window as it was at first.
    fn rest(&mut self) {
        self.log.push("rest".into());
        while !self.open.is_empty() {
            // the files stay the size they were: what grows is the window's
            for name in self
                .current()
                .map(|o| std::mem::take(&mut o.now))
                .unwrap_or_default()
            {
                self.send("measure.remove", json!({"name": name}));
            }
            self.check();
            self.save();
            self.close();
        }
        self.h.state_mut().set_theme(Brightness::Light);
        self.h.state_mut().set_language("en-US");
        self.h.state_mut().show_tab(Tab::Report);
        self.h.set_size(egui::vec2(1280.0, 800.0));
        self.settle();
        // the threads and files of the documents closed go on their own
        let mut before = 0;
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end {
            self.h.step();
            let now = threads();
            if now == before {
                break;
            }
            before = now;
            std::thread::sleep(Duration::from_millis(400));
        }
        self.no_error();
        assert_eq!(self.h.state().status, "", "after {}", self.said());
    }

    /// Once nobody touches it, the window asks for no frame.
    fn idle(&mut self, what: &str) {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            for _ in 0..5 {
                self.h.step();
            }
            // (the caret of a text being typed in blinks, twice a second at most)
            let next = self.h.output().viewport_output.values();
            let next = next.map(|v| v.repaint_delay).min().unwrap_or(Duration::MAX);
            if next >= Duration::from_millis(400) {
                return;
            }
            assert!(
                Instant::now() < end,
                "{what}: the window keeps drawing: {:?}, after {}",
                self.h.ctx.repaint_causes(),
                self.said()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The median time of a frame of one same page.
    fn frame(&mut self) -> Duration {
        self.open_file(0);
        for _ in 0..10 {
            self.h.step();
        }
        let mut took: Vec<Duration> = (0..41)
            .map(|_| {
                let start = Instant::now();
                self.h.step();
                start.elapsed()
            })
            .collect();
        took.sort();
        self.close();
        took[took.len() / 2]
    }

    fn held(&self) -> Held {
        // the pictures of the report templates are kept, once in each language the day shows
        let manager = self.h.ctx.tex_manager();
        let manager = manager.read();
        let ours = manager.allocated();
        let textures = ours
            .filter(|(_, t)| !t.name.starts_with("bicraft-template-"))
            .count();
        Held {
            threads: threads(),
            files: entries("/proc/self/fd"),
            textures,
            egui: self.h.ctx.data(|d| d.len()),
            mib: bicraft_mem::process_resident_bytes().unwrap_or(0) as f64 / 1048576.0,
        }
    }
}

/// The entries of a folder of `/proc` (0 where there is none: not compared there).
fn entries(dir: &str) -> usize {
    std::fs::read_dir(dir).map_or(0, Iterator::count)
}

fn threads() -> usize {
    entries("/proc/self/task")
}

#[test]
fn a_window_open_for_days_holds_no_more_than_on_the_first() {
    let rounds = number("BICRAFT_DAY_ROUNDS", 6) as usize;
    let acts = number("BICRAFT_DAY_ACTS", 25);
    let seed = number("BICRAFT_DAY_SEED", 0xDA75);
    println!("a long day: {rounds} rounds of {acts} acts, seed {seed}");
    let dir = TempDir::new("long-day");
    let web = web();
    let paths: Vec<PathBuf> = (0..FILES).map(|i| make(dir.path(), i, web.port)).collect();
    let app = bicraft_desktop::app_with(
        "en-US",
        Some(dir.path().join("settings.json")),
        Some(dir.path().join("recovery")),
    );
    let h = Harness::builder()
        .with_size(egui::vec2(1280.0, 800.0))
        .build_ui_state(
            |ui, app: &mut App| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    let mut day = Day {
        h,
        rng: Rng(seed | 1),
        web,
        paths,
        saved: vec![Measures::new(); FILES],
        open: Vec::new(),
        log: Vec::new(),
        counts: BTreeMap::new(),
        made: 0,
    };
    let mut held = Vec::new();
    for round in 0..rounds {
        for _ in 0..acts {
            day.act();
        }
        if !day.open.is_empty() {
            day.idle("with files open");
        }
        day.rest();
        let frame = day.frame();
        day.rest();
        day.idle("with every file closed");
        let now = day.held();
        println!(
            "round {round}: {} threads, {} files, {} textures, {} values of egui's, {:.0} MiB, a frame {:.1} ms",
            now.threads,
            now.files,
            now.textures,
            now.egui,
            now.mib,
            frame.as_secs_f64() * 1000.0
        );
        held.push(now);
    }
    println!("acts: {:?}", day.counts);
    // what the first rounds had not met yet is made once: compared from the middle on
    let (first, last) = (held[rounds / 2], held[rounds - 1]);
    for (what, of) in [
        ("threads", (|h| h.threads) as fn(&Held) -> usize),
        ("open files", |h| h.files),
        ("textures", |h| h.textures),
    ] {
        let all: Vec<usize> = held.iter().map(of).collect();
        assert!(of(&last) <= of(&first) + 2, "{what}: {all:?}");
    }
    let mib: Vec<f64> = held.iter().map(|h| h.mib.round()).collect();
    assert!(last.mib <= first.mib * 1.5, "memory, in MiB: {mib:?}");
}
