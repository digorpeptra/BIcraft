//! Two people on one report for a day, and five who read it (docs/dev/web-deployment.md, "Two editors on
//! one report"): seven browsers on one `bicraft-cli serve`, each behind a proxy of its own that signs
//! its person in and that can lose the network. Both editors act at once, at random, through their
//! pages; after each round both pages show the session's report, and the readers' never half a change.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::embedding::http;
use super::{Kill, Page, TempDir, Which, driven, free_port, shots_dir, spawn};

/// The network is there.
pub(super) const THERE: u8 = 0;
/// Nothing leaves the page.
pub(super) const CUT: u8 = 1;
/// What the page sends arrives, no answer comes back.
const DEAF: u8 = 2;
/// The network is there, and a file the page asks the server to open waits at the door.
pub(super) const OPENS_LATE: u8 = 3;

/// Somebody's way to the server: a proxy that says who they are, as an identity proxy does.
pub(super) struct Line {
    pub(super) at: String,
    state: Arc<AtomicU8>,
    open: Arc<Mutex<Vec<TcpStream>>>,
    /// The files that waited at the door ([`OPENS_LATE`]).
    late: Arc<AtomicUsize>,
}

impl Line {
    pub(super) fn new(server: &str, person: &'static str) -> Line {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let line = Line {
            at: l.local_addr().unwrap().to_string(),
            state: Arc::default(),
            open: Arc::default(),
            late: Arc::default(),
        };
        let (server, state, open) = (server.to_string(), line.state.clone(), line.open.clone());
        let late = line.late.clone();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(c) = c else { break };
                let (server, state, open) = (server.clone(), state.clone(), open.clone());
                let late = late.clone();
                std::thread::spawn(move || relay(c, &server, person, &state, &open, &late));
            }
        });
        line
    }

    /// How many files have waited at the door.
    pub(super) fn late(&self) -> usize {
        self.late.load(Ordering::SeqCst)
    }

    /// The network becomes `state`, and nothing that was open is lost.
    pub(super) fn turns(&self, state: u8) {
        self.state.store(state, Ordering::SeqCst);
    }

    /// The network becomes `state`; what was open is lost.
    pub(super) fn becomes(&self, state: u8) {
        self.state.store(state, Ordering::SeqCst);
        for s in self.open.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

/// One request and its answer. The control channel is the test's own and always passes.
fn relay(
    c: TcpStream,
    server: &str,
    person: &str,
    state: &AtomicU8,
    open: &Mutex<Vec<TcpStream>>,
    late: &AtomicUsize,
) -> Option<()> {
    let mut r = BufReader::new(c.try_clone().ok()?);
    let (mut head, mut length) = (String::new(), 0u64);
    loop {
        let mut line = String::new();
        if r.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(n) = lower.strip_prefix("content-length:") {
            length = n.trim().parse().ok()?;
        }
        if line.trim().is_empty() {
            break;
        }
        // one request a connection, so that each says who sends it
        if !lower.starts_with("connection:") {
            head.push_str(&line);
        }
    }
    let ours = head.contains("/api/control");
    let now = state.load(Ordering::SeqCst);
    if now == CUT && !ours {
        return None;
    }
    if now == OPENS_LATE && head.starts_with("POST") && head.contains("/view/api/session") {
        late.fetch_add(1, Ordering::SeqCst);
        while state.load(Ordering::SeqCst) == OPENS_LATE {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    let mut up = TcpStream::connect(server).ok()?;
    if !ours {
        open.lock()
            .unwrap()
            .extend([c.try_clone().ok()?, up.try_clone().ok()?]);
    }
    write!(
        up,
        "{head}X-Forwarded-User: {person}\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    std::io::copy(&mut (&mut r).take(length), &mut up).ok()?;
    let answered = if now == DEAF && !ours {
        std::io::copy(&mut up, &mut std::io::sink())
    } else {
        std::io::copy(&mut up, &mut &c)
    };
    // whichever end left, the other is told (`open` holds a copy of both)
    for end in [&c, &up] {
        let _ = end.shutdown(Shutdown::Both);
    }
    answered.ok().map(|_| ())
}

pub(super) const APP: &str = "/w/ws1/view/app/";

/// One step of an editor's, as far as measures go.
#[derive(Clone, Debug)]
enum Step {
    Added(String),
    Removed(String),
    Other,
}

/// An editor: acts through the control channel of their page, as its buttons do.
struct Editor {
    name: &'static str,
    line: Line,
    /// The server itself, for what the test asks as this person beside the page.
    server: String,
    control: String,
    dice: u64,
    n: usize,
    done: Vec<Step>,
    undone: Vec<Step>,
    /// The measures this round's acts added (`true`) or took away.
    touched: BTreeMap<String, bool>,
}

impl Editor {
    fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        let headers = format!(
            "Content-Type: application/json\r\nX-Bicraft-Control: {}\r\n",
            self.control
        );
        let body = json!({"method": method, "params": params}).to_string();
        let (status, _, text) = http(&self.line.at, "POST", "/w/ws1/view/api/control", &headers, &body);
        let v: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{status} {e}: {text}"));
        match v["ok"] == true {
            true => Ok(v["result"].clone()),
            false => Err(v["error"].to_string()),
        }
    }

    fn mcp(&self, tool: &str, args: Value) -> Value {
        mcp(&self.server, self.name, tool, args)
    }

    fn run(&self, command: &str, params: Value) -> Value {
        self.mcp("run_command", json!({"command": command, "params": params}))
    }

    fn wait_ready(&self) {
        let start = Instant::now();
        while let Err(e) = self.ask("ui.wait", json!({"timeout": 50})) {
            assert!(start.elapsed() < Duration::from_secs(180), "{}: {e}", self.name);
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// Waits until the page shows revision `revision`; what it shows.
    fn shows(&self, revision: &Value) -> Value {
        let start = Instant::now();
        loop {
            let s = self.ask("ui.inspect", json!({}));
            match s {
                Ok(s) if s["revision"] == *revision => return s,
                s if start.elapsed() > Duration::from_secs(40) => {
                    panic!("{}'s page is not at {revision}: {s:?}", self.name)
                }
                _ => std::thread::sleep(Duration::from_millis(30)),
            }
        }
    }

    fn roll(&mut self, n: u64) -> u64 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 7;
        self.dice ^= self.dice << 17;
        self.dice % n
    }

    /// `step` was made (`made`) or taken back.
    fn touch(&mut self, step: &Step, made: bool) {
        match step {
            Step::Added(m) => self.touched.insert(m.clone(), made),
            Step::Removed(m) => self.touched.insert(m.clone(), !made),
            Step::Other => None,
        };
    }

    /// How many undo steps this person has.
    fn steps(&self) -> usize {
        let h = self.run("edit.history", json!({}));
        h["undo"].as_array().unwrap().len()
    }

    /// One act at random on the page. What was refused changed nothing, and the page said why.
    fn act(&mut self, pages: &[String], shared: &str, measures: &[String]) -> String {
        self.n += 1;
        let n = self.n * 2 + usize::from(self.name == "bob");
        let before = self.steps();
        let own = format!("{} {n}", self.name);
        let any = |e: &mut Editor| {
            let k = e.roll(measures.len().max(1) as u64) as usize;
            measures.get(k).cloned()
        };
        let on = |more: Value| {
            let mut p = json!({"page": pages[1], "visual": shared});
            p.as_object_mut()
                .unwrap()
                .extend(more.as_object().unwrap().clone());
            p
        };
        let (id, params, step) = match self.roll(17) {
            0..=2 => {
                let p = json!({"table": "Sales", "name": own, "expression": format!("[Total] + {n}")});
                ("measure.add", p, Step::Added(own))
            }
            3 | 4 => match any(self) {
                Some(m) => ("measure.remove", json!({"name": m}), Step::Removed(m)),
                None => return "nothing to remove".into(),
            },
            5 => (
                "measure.set",
                json!({"name": "Both", "expression": format!("{n}")}),
                Step::Other,
            ),
            6 => (
                "measure.set",
                json!({"name": "Both", "description": format!("d{n}")}),
                Step::Other,
            ),
            7 => (
                "visual.set_title",
                on(json!({"title": format!("T{n}")})),
                Step::Other,
            ),
            8 => {
                let p = json!({"page": pages[1], "visuals": [{"visual": shared, "x": n % 600}]});
                ("visual.move", p, Step::Other)
            }
            9 | 10 => {
                // the measure and the name of its page, as one: an agent of this person's
                self.mcp("batch", json!({"atomic": true, "commands": [
                    {"command": "measure.set", "params": {"name": "Stamp", "expression": format!("{n}")}},
                    {"command": "page.rename", "params": {"page": pages[0], "display_name": format!("Stamp {n}")}}]}));
                self.done.push(Step::Other);
                self.undone.clear();
                return format!("stamp {n}");
            }
            11..=13 => ("edit.undo", json!({}), Step::Other),
            14 => ("edit.redo", json!({}), Step::Other),
            15 => ("file.save", json!({}), Step::Other),
            _ => ("model.refresh", json!({}), Step::Other),
        };
        let r = self.ask("command", json!({"command": id, "params": params}));
        // what became of it, whatever the page heard
        let after = self.steps();
        let network = self.line.state.load(Ordering::SeqCst);
        if let Err(e) = &r {
            assert!(!e.is_empty(), "{id}: refused without a word");
            assert!(
                network == DEAF || after == before,
                "{id} failed ({e}) and left a step"
            );
        }
        match id {
            "file.save" | "model.refresh" => {
                assert!(r.is_ok() || network != THERE, "{id}: {r:?}");
            }
            "edit.undo" if after < before => {
                let step = self.done.pop().unwrap();
                self.touch(&step, false);
                self.undone.push(step);
            }
            "edit.redo" if after > before => {
                let step = self.undone.pop().unwrap();
                self.touch(&step, true);
                self.done.push(step);
            }
            "edit.undo" | "edit.redo" => assert!(r.is_err(), "{id} did nothing and said so to nobody"),
            _ if after > before => {
                self.touch(&step, true);
                self.done.push(step);
                self.undone.clear();
            }
            _ => assert!(r.is_err(), "{id} did nothing and said so to nobody"),
        }
        format!(
            "{id} {params} -> {}",
            if r.is_ok() { "ok".into() } else { format!("{r:?}") }
        )
    }
}

/// The model's measures but those of the report itself.
fn measures(e: &Editor) -> BTreeSet<String> {
    let v = e.run("model.summary", json!({}));
    let tables = v["tables"].as_array().unwrap_or_else(|| panic!("{v}")).iter();
    tables
        .flat_map(|t| t["measures"].as_array().unwrap_or_else(|| panic!("{v}")))
        .map(|m| m["name"].as_str().or(m.as_str()).unwrap().to_string())
        .filter(|m| m.starts_with("ada ") || m.starts_with("bob "))
        .collect()
}

/// A tool `person`'s agent calls, on the server itself.
pub(super) fn mcp(at: &str, person: &str, tool: &str, args: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": tool, "arguments": args, "_meta": {
            "io.modelcontextprotocol/protocolVersion": bicraft_mcp::http::HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}});
    let headers = format!(
        "Content-Type: application/json\r\nAccept: application/json\r\nMCP-Protocol-Version: {}\r\n\
         Mcp-Method: tools/call\r\nMcp-Name: {tool}\r\nX-Forwarded-User: {person}\r\n",
        bicraft_mcp::http::HTTP_PROTOCOL_VERSION
    );
    let (status, _, text) = http(at, "POST", "/w/ws1/mcp", &headers, &body.to_string());
    assert_eq!(status, 200, "{text}");
    let v: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["result"]["isError"], false, "{tool}: {text}");
    v["result"]["structuredContent"].clone()
}

/// A report whose page `Stamp 0` holds a card of `[Stamp]`, always changed with the page's name.
///
/// Returns the names of its two pages and of the visual both editors work on.
fn write_report(folder: &Path) -> (Vec<String>, String) {
    std::fs::create_dir_all(folder).unwrap();
    let rows = r##"#table({"Product", "Amount"}, {{"Apples", 100}, {"Pears", 50}})"##;
    let mut s = bicraft_engine::Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Product", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Both", "expression": "0"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Stamp", "expression": "0", "format_string": "0"}),
        ),
        ("report.new", json!({})),
        (
            "page.rename",
            json!({"page": "Page 1", "display_name": "Stamp 0"}),
        ),
        ("page.add", json!({"display_name": "Work"})),
        (
            "visual.add",
            json!({"page": "Stamp 0", "visual_type": "tableEx", "x": 20, "y": 20, "width": 400,
            "height": 300, "fields": [{"role": "Values", "field": "[Stamp]"}]}),
        ),
        (
            "visual.add",
            json!({"page": "Work", "visual_type": "card", "x": 20, "y": 20, "width": 400,
            "height": 300, "title": "Shared", "fields": [{"role": "Values", "field": "[Total]"}]}),
        ),
        ("file.save_as", json!({"path": folder.join("shop.pbip")})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let pages = &s.report.as_ref().unwrap().pages;
    let names = pages.iter().map(|p| p.name.clone()).collect();
    (names, pages[1].visuals[0].name.clone())
}

pub(super) fn serve(
    root: &Path,
    listen: &str,
    control: &Path,
    recovery: &Path,
    origins: &[String],
    more: &[&str],
) -> Option<(Kill, String)> {
    let mut args = vec![
        "serve",
        "--root",
        root.to_str()?,
        "--listen",
        listen,
        "--viewer-control",
        "--viewer-control-file",
        control.to_str()?,
        "--recovery-dir",
        recovery.to_str()?,
        "--trusted-proxy",
        "127.0.0.1/32",
        "--grant",
        "user:ada=ws1",
        "--grant",
        "user:bob=ws1",
        "--queue",
        "32",
        "--drain-on-stdin-close",
        // everybody comes from one address here
        "--max-connections",
        "256",
        "--max-connections-per-address",
        "256",
    ];
    for r in [
        "user:r0=ws1",
        "user:r1=ws1",
        "user:r2=ws1",
        "user:r3=ws1",
        "user:r4=ws1",
    ] {
        args.extend(["--reader-grant", r]);
    }
    for o in origins {
        args.extend(["--allow-origin", o]);
    }
    args.extend(more);
    let server = spawn(&args, "UI control channel relayed")?;
    let token: Value = serde_json::from_str(&std::fs::read_to_string(control).unwrap()).unwrap();
    Some((server, token["token"].as_str().unwrap().to_string()))
}

/// What a reader's page says: its words, watched from inside. `window.halves` lists what it showed
/// while the page's name and the table's value were not of one change, `window.looks` counts.
const WATCH: &str = "(() => {
  window.halves = []; window.looks = 0; window.last = '';
  const look = () => {
    const words = document.getElementById('bicraft_words');
    const name = words?.querySelector('h1')?.textContent.match(/Stamp (\\d+)/);
    const cell = words?.querySelector('td')?.textContent;
    if (!name || !cell) return;
    window.looks++;
    if (window.last !== name[1]) { window.last = name[1]; window.changes = (window.changes ?? 0) + 1; }
    if (name[1] !== cell) window.halves.push(name[0] + ' shows ' + cell);
  };
  new MutationObserver(look).observe(document.getElementById('bicraft_words'),
    {childList: true, characterData: true, subtree: true});
  setInterval(look, 50);
  return true;
})()";
const WORDS: &str = "document.getElementById('bicraft_words')?.textContent";

/// The day, see the module docs.
pub fn two_editors_for_a_day(which: Which) {
    let rounds = std::env::var("BICRAFT_EDITOR_ROUNDS")
        .ok()
        .and_then(|n| n.parse().ok());
    let rounds: usize = rounds.unwrap_or(150);
    let Some(exe) = driven(which) else {
        return;
    };
    let tmp = TempDir::new("browser-editors");
    let root = tmp.path().join("root");
    let (page_names, shared) = write_report(&root.join("ws1"));
    let (control, recovery) = (tmp.path().join("control.json"), tmp.path().join("recovery"));
    let listen = format!("127.0.0.1:{}", free_port());
    let people = ["ada", "bob", "r0", "r1", "r2", "r3", "r4"];
    let lines: Vec<Line> = people.iter().map(|p| Line::new(&listen, p)).collect();
    let origins: Vec<String> = lines.iter().map(|l| format!("http://{}", l.at)).collect();
    let start = || serve(&root, &listen, &control, &recovery, &origins, &[]);
    let Some((mut server, token)) = start() else {
        return;
    };
    let shots = shots_dir(&tmp, "editors");
    mcp(&listen, "ada", "open_file", json!({"path": "shop.pbip"}));
    let mut pages: Vec<Box<dyn Page>> = people
        .iter()
        .zip(&origins)
        .map(|(who, at)| exe.open(&tmp.path().join(who), &format!("{at}{APP}")))
        .collect();
    let mut readers = pages.split_off(2);
    let mut editors: Vec<Editor> = lines
        .into_iter()
        .zip([("ada", 77), ("bob", 4_242)])
        .map(|(line, (name, dice))| Editor {
            name,
            line,
            server: listen.clone(),
            control: token.clone(),
            dice,
            n: 0,
            done: Vec::new(),
            undone: Vec::new(),
            touched: BTreeMap::new(),
        })
        .collect();
    for e in &editors {
        e.wait_ready();
    }
    let watch = |readers: &mut Vec<Box<dyn Page>>| {
        for (i, r) in readers.iter_mut().enumerate() {
            let start = Instant::now();
            while r.eval(&format!("/Report page: Stamp \\d+/.test({WORDS} ?? '')")) != true {
                let late = start.elapsed() > Duration::from_secs(120);
                assert!(!late, "reader {i} never started: {}", r.eval(WORDS));
                r.listen(Duration::from_millis(100));
            }
            assert_eq!(r.eval(WATCH), true);
        }
    };
    watch(&mut readers);
    let mut alive = measures(&editors[0]);
    let (mut acts, mut refused, mut changes) = (0, 0, 0);
    let mut looks = |readers: &mut Vec<Box<dyn Page>>| {
        for (i, r) in readers.iter_mut().enumerate() {
            assert_eq!(r.eval("window.halves.join()"), "", "reader {i} saw half a change");
            changes += r.eval("window.changes").as_u64().unwrap_or(0);
        }
    };
    for round in 1..=rounds {
        // one of them loses the network for a round: nothing leaves, or no answer comes back
        let lost = match round % 20 {
            7 => Some((round / 20 % 2, CUT)),
            14 => Some((round / 20 % 2, DEAF)),
            _ => None,
        };
        if let Some((who, how)) = lost {
            editors[who].line.becomes(how);
        }
        let now: Vec<String> = alive.iter().cloned().collect();
        let said: Vec<String> = std::thread::scope(|sc| {
            let work: Vec<_> = editors
                .iter_mut()
                .map(|e| {
                    let (page_names, shared, now) = (&page_names, &shared, &now);
                    sc.spawn(move || e.act(page_names, shared, now))
                })
                .collect();
            let done = work.into_iter().map(|w| w.join());
            done.map(|d| d.unwrap_or_else(|e| std::panic::resume_unwind(e)))
                .collect()
        });
        eprintln!("round {round} {lost:?}: {said:?}");
        acts += said.len();
        refused += said.iter().filter(|s| s.contains("Err(")).count();
        if let Some((who, _)) = lost {
            editors[who].line.becomes(THERE);
        }
        // both pages come to the session as it is, and show the same report
        let revision = editors[0].run("session.revision", json!({}))["revision"].clone();
        let (a, b) = (editors[0].shows(&revision), editors[1].shows(&revision));
        assert_eq!(
            (&a["pages"], &a["dirty"]),
            (&b["pages"], &b["dirty"]),
            "round {round}"
        );
        // no measure came or went but by an act of theirs
        let then = measures(&editors[0]);
        let mine = |m: &String| {
            editors
                .iter()
                .filter_map(|e| e.touched.get(m).copied())
                .collect::<Vec<_>>()
        };
        for m in alive.union(&then) {
            let acts = mine(m);
            let expected = match acts[..] {
                [] => alive.contains(m),
                [there] => there,
                // both at once: whoever came last
                _ => continue,
            };
            assert_eq!(
                then.contains(m),
                expected,
                "round {round}: `{m}`, {acts:?} {said:?}"
            );
        }
        for e in &mut editors {
            e.touched.clear();
        }
        alive = then;
        if round % 30 == 0 {
            looks(&mut readers);
        }
        if round == rounds / 2 {
            looks(&mut readers);
            // the server goes with what is not saved, and comes back
            editors[0].run(
                "measure.add",
                json!({"table": "Sales", "name": "ada 1", "expression": "1"}),
            );
            editors[1].run(
                "measure.add",
                json!({"table": "Sales", "name": "bob 0", "expression": "1"}),
            );
            let whole = measures(&editors[0]);
            drop(server);
            let Some((again, token)) = start() else {
                panic!("the server did not start again")
            };
            server = again;
            // the pages ask, in their banner, to be loaded again
            std::thread::sleep(Duration::from_secs(8));
            readers[0].picture(&shots.join("editors-2-reader.png"));
            eprintln!("READER SAYS {}", readers[0].eval(WORDS));
            pages[0].picture(&shots.join("editors-2-restart.png"));
            for e in &mut editors {
                e.control.clone_from(&token);
            }
            editors[0].run("file.open", json!({"path": "shop.pbip"}));
            let back = editors[0].run("recovery.apply", json!({}));
            assert_eq!(back["complete"], true, "{back}");
            assert_eq!(measures(&editors[0]), whole, "the restart lost a change");
            for p in pages.iter_mut().chain(&mut readers) {
                p.eval("location.reload()");
            }
            for e in &mut editors {
                e.wait_ready();
                e.done.clear();
                e.undone.clear();
            }
            // a new day: nothing left to undo
            editors[0].run("file.save", json!({}));
            editors[0].run("file.open", json!({"path": "shop.pbip"}));
            watch(&mut readers);
            alive = measures(&editors[0]);
        }
    }
    looks(&mut readers);
    pages[0].picture(&shots.join("editors-3-end.png"));
    eprintln!("{acts} acts, {refused} refused, {changes} changes of the readers' pages");
    assert!(changes > 20, "the readers saw nothing change");
    drop(server);
}
