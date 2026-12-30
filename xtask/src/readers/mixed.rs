//! `cargo xtask readers mixed`: readers of five reports on one server under four roles, while an
//! editor changes a measure and a role, saves, takes edits back and refreshes other rows.
//! Role: check http session (cli)
//!
//! Each report goes back and forth between four saved states: a measure and a role written one way or
//! the other, over one set of rows or the other. An answer is right when a reader alone, on a server
//! just started, gets the same from one of the states that the report had while the question was
//! asked. Every byte a reader held to a role receives, refusals included, is searched for the names
//! of the regions that the role hides.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::net::Shutdown;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Answers, Reader, Seen, Server, USAGE, client, hash, report_commands, spawn, tokens};
use crate::engine_bench::{cents, csv_file, generate, sale, splitmix, ymd};
use crate::load::{percentile, proc_cpu, proc_now};

/// The reports, each in a workspace of its own; the last two are projects, whose rows a refresh keeps
/// beside them.
const REPORTS: [(&str, &str); 5] = [
    ("sales", "readers.pbix"),
    ("stores", "readers.pbix"),
    ("months", "readers.pbix"),
    ("keys", "readers.pbip"),
    ("own", "readers.pbip"),
];
/// The states of a report: the edited half in the first bit, the refreshed half in the second.
const STATES: usize = 4;
const CUSTOMERS: u64 = 20_000;
/// The visits played on each report.
const VISITS: usize = 4;
/// Where the questions asked over MCP stand among the visits.
const ASKED: usize = 1000;
/// Minutes of evaluation: it ends when its reader leaves.
const HEAVY: &str =
    "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 100000), SUMX(GENERATESERIES(1, 100000), [Value] * RAND())))";

/// Questions of an agent, some of which fail on a value of the rows: neither the answer nor the
/// message may tell of a hidden row.
const QUESTIONS: [&str; 10] = [
    "EVALUATE SUMMARIZECOLUMNS(Magasin[Region], \"CA\", [CA], \"n\", COUNTROWS(Ventes)) ORDER BY Magasin[Region]",
    "EVALUATE ADDCOLUMNS(VALUES(Magasin[Region]), \"x\", VALUE(Magasin[Region])) ORDER BY Magasin[Region] DESC",
    "EVALUATE TOPN(5, SUMMARIZECOLUMNS(Magasin[Region], Produit[Produit], \"CA\", [CA]), [CA], DESC, Produit[Produit]) ORDER BY [CA] DESC, Produit[Produit]",
    "EVALUATE ROW(\"a\", CONCATENATEX(ALL(Magasin[Region]), Magasin[Region], \",\", Magasin[Region]))",
    "EVALUATE ROW(\"part\", DIVIDE([CA], CALCULATE([CA], REMOVEFILTERS())), \"n\", COUNTROWS(ALLNOBLANKROW(Magasin)))",
    "EVALUATE ADDCOLUMNS(VALUES(Calendrier[Annee]), \"CA\", [CA], \"avant\", [CA N-1], \"clients\", [Nb clients]) ORDER BY Calendrier[Annee]",
    "EVALUATE ROW(\"e\", IF(MAX(Magasin[Region]) <> \"\", ERROR(\"Last: \" & MAX(Magasin[Region]))))",
    "EVALUATE ROW(\"un\", SELECTEDVALUE(Magasin[Region], \"several\"), \"one\", LOOKUPVALUE(Magasin[Region], Magasin[MagasinKey], 7))",
    "EVALUATE FILTER(ALL(Magasin), DATEVALUE(Magasin[Region]) > 0)",
    "EVALUATE TOPN(20, SUMMARIZECOLUMNS(Magasin[Magasin], Calendrier[Annee], \"CA\", [CA], \"Qte\", [Qte]), Magasin[Magasin], ASC, Calendrier[Annee], ASC) ORDER BY Magasin[Magasin], Calendrier[Annee]",
];

struct Opts {
    bin: PathBuf,
    judge: PathBuf,
    out: PathBuf,
    rows: u64,
    readers: usize,
    duration: Duration,
    think: Duration,
    change: Duration,
    server_args: Vec<String>,
    json: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        bin: PathBuf::new(),
        judge: PathBuf::new(),
        out: PathBuf::new(),
        rows: 200_000,
        readers: 50,
        duration: Duration::from_secs(60),
        think: Duration::from_millis(1000),
        change: Duration::from_millis(3000),
        server_args: Vec::new(),
        json: None,
    };
    let mut it = args.iter();
    while let Some(flag) = it.next() {
        let v = it
            .next()
            .ok_or_else(|| format!("{flag} needs a value\n\n{USAGE}"))?;
        let number = || v.parse::<u64>().map_err(|_| format!("{flag}: not a number: {v}"));
        match flag.as_str() {
            "--bin" => o.bin = v.into(),
            "--judge-bin" => o.judge = v.into(),
            "--out" => o.out = v.into(),
            "--rows" => o.rows = number()?.max(1),
            "--readers" => o.readers = usize::try_from(number()?.clamp(1, 1000)).unwrap_or(1),
            "--duration" => o.duration = Duration::from_secs(number()?.max(1)),
            "--think-ms" => o.think = Duration::from_millis(number()?),
            "--change-ms" => o.change = Duration::from_millis(number()?),
            "--server-arg" => o.server_args.push(v.clone()),
            "--json" => o.json = Some(v.into()),
            _ => return Err(format!("unknown argument `{flag}`\n\n{USAGE}")),
        }
    }
    if !o.bin.is_file() || o.out.as_os_str().is_empty() {
        return Err(format!("--bin must name a file, --out a folder\n\n{USAGE}"));
    }
    if o.judge.as_os_str().is_empty() {
        o.judge = o.bin.clone();
    }
    Ok(o)
}

// ---------------------------------------------------------------------------------------------
// The reports

/// The report of workspace `k`: the pages of `readers gen` over other fields.
fn commands(k: usize) -> Vec<Value> {
    let other: &[(&str, &str)] = match k {
        1 => &[
            ("Produit[Produit]", "Magasin[Magasin]"),
            ("[Rang produit]", "[CA N-1]"),
        ],
        2 => &[
            ("Produit[Produit]", "Calendrier[AnneeMois]"),
            ("[Rang produit]", "[CA YTD]"),
        ],
        3 => &[
            ("Ventes[ClientKey]", "Ventes[ProduitKey]"),
            ("Produit[SousCategorie]", "Magasin[Region]"),
        ],
        4 => &[("[Nb clients]", "[Qui]"), ("[Rang produit]", "[Part CA]")],
        _ => &[],
    };
    let mut list = report_commands();
    for c in &mut list {
        let mut text = c.to_string();
        for (from, to) in other {
            text = text.replace(&format!("\"{from}\""), &format!("\"{to}\""));
        }
        if let Ok(v) = serde_json::from_str(&text) {
            *c = v;
        }
    }
    // the last digit of the reader's name: an answer of its own for each
    list.insert(
        0,
        json!({"command": "measure.add", "params": {"table": "Ventes", "name": "Qui",
               "expression": "RIGHT(USERPRINCIPALNAME(), 1)"}}),
    );
    list
}

fn folder(o: &Opts, k: usize) -> PathBuf {
    o.out.join("root").join(REPORTS.get(k).map_or("", |r| r.0))
}

/// The rows a refresh of state `half` reads, beside the root the server sees.
fn rows_file(o: &Opts, half: usize) -> PathBuf {
    o.out.join(format!("Ventes-{half}.csv"))
}

/// Makes the five reports under `--out`, unless they are there.
fn prepare(o: &Opts) -> Result<(), String> {
    let ready = o.out.join(format!("ready-{}", o.rows));
    if ready.is_file() {
        return Ok(());
    }
    let err = |e: std::io::Error| format!("{}: {e}", o.out.display());
    std::fs::create_dir_all(o.out.join("root")).map_err(err)?;
    let days = crate::engine_bench::calendar_days() as u64;
    csv_file(
        &rows_file(o, 1),
        "Date,ProduitKey,MagasinKey,ClientKey,Quantite,Montant",
        o.rows + o.rows / 10,
        |k, s| {
            use std::fmt::Write as _;
            let (day, p, st, c, q, a) = sale(k + 5_000_000_000, CUSTOMERS, days);
            let (y, m, d) = ymd(day as i64);
            let _ = write!(s, "{y:04}-{m:02}-{d:02},{p},{st},{c},{q},{}", cents(a));
        },
    )?;
    for (k, (_, file)) in REPORTS.iter().enumerate() {
        let dir = folder(o, k);
        generate(&dir, o.rows, CUSTOMERS)?;
        if k == 0 {
            std::fs::copy(dir.join("Ventes.csv"), rows_file(o, 0)).map_err(err)?;
        }
        let dir = crate::engine_bench::plain_dir(&dir)?;
        let mut list = crate::engine_bench::build_commands(&dir, &dir.join(file));
        let list = list.as_array_mut().ok_or("no build commands")?;
        let save = list.pop().ok_or("no build commands")?;
        let report = |c: &Value| c.get("command").and_then(Value::as_str) == Some("report.new");
        let end = list.iter().position(report).map_or(list.len(), |i| i + 1);
        list.truncate(end);
        list.extend(commands(k));
        list.push(save);
        let file = o.out.join(format!("report-{k}.json"));
        std::fs::write(&file, Value::Array(list.clone()).to_string()).map_err(err)?;
        let mut c = Command::new(&o.bin);
        c.args(["run", "--file"]).arg(&file).stdout(Stdio::null());
        crate::run(c, "bicraft-cli run (a report of the mixed readers)")?;
    }
    std::fs::write(ready, "").map_err(err)
}

// ---------------------------------------------------------------------------------------------
// The server and its editor

fn start(o: &Opts, bin: &Path, file: &Path, secrets: &[String]) -> Result<Server, String> {
    let mut c = Command::new(bin);
    c.args(["serve", "--listen", "127.0.0.1:0", "--root"])
        .arg(o.out.join("root"))
        .arg("--api-tokens")
        .arg(file);
    for (name, _) in REPORTS {
        c.args(["--grant", &format!("token:owner={name}")]);
    }
    for i in 0..o.readers {
        let (name, role) = identity(i);
        let ws = REPORTS.get(report_of(o, i)).map_or("", |r| r.0);
        let grant = match role {
            None => format!("token:{name}={ws}"),
            Some(role) => format!("token:{name}={ws}:{role}"),
        };
        c.args(["--reader-grant", &grant]);
    }
    c.args(["--max-connections", "512", "--max-connections-per-address", "512"]);
    c.args(&o.server_args);
    let server = spawn(c, secrets, REPORTS[0].0)?;
    for (k, (_, file)) in REPORTS.iter().enumerate() {
        run_command(
            &at(&server, k),
            "file.open",
            json!({"path": file, "data_root": "."}),
        )?;
    }
    Ok(server)
}

fn at(s: &Server, k: usize) -> client::Endpoint {
    client::Endpoint {
        workspace: REPORTS.get(k).map_or("", |r| r.0).into(),
        ..s.owner.clone()
    }
}

fn run_command(ep: &client::Endpoint, command: &str, params: Value) -> Result<Value, String> {
    let r = client::call(
        ep,
        "run_command",
        json!({"command": command, "params": params}),
        false,
    )?;
    if r.get("isError") == Some(&Value::Bool(true)) {
        return Err(format!("{} {command}: {}", ep.workspace, client::tool_text(&r)));
    }
    Ok(r)
}

/// The edits that bring the edited half of a state.
fn edits(half: usize) -> [(&'static str, Value); 2] {
    let (formula, region) = if half == 0 {
        ("SUM(Ventes[Montant])", 3)
    } else {
        ("SUMX(Ventes, Ventes[Montant] * 2) + 1", 4)
    };
    [
        ("measure.set", json!({"name": "CA", "expression": formula})),
        (
            "role.set_filter",
            json!({"role": "Region 3", "table": "Magasin",
                   "filter_expression": format!("Magasin[Region] = \"Region{region}\"")}),
        ),
    ]
}

/// Writes the rows of `half` where the report `k` reads them, and refreshes it.
fn refresh(o: &Opts, ep: &client::Endpoint, k: usize, half: usize) -> Result<(), String> {
    let (to, new) = (folder(o, k).join("Ventes.csv"), folder(o, k).join("Ventes.new"));
    std::fs::copy(rows_file(o, half), &new)
        .and_then(|_| std::fs::rename(&new, &to))
        .map_err(|e| format!("{}: {e}", to.display()))?;
    run_command(ep, "model.refresh", json!({"data_root": "."})).map(|_| ())
}

/// The state of a report over time: each with the moment its save began and the one after which it
/// was no longer given.
type Times = Vec<(usize, Instant, Option<Instant>)>;

/// Changes the report `k` once: from `state`, the one it then has.
fn change(
    o: &Opts,
    ep: &client::Endpoint,
    k: usize,
    state: usize,
    kind: u64,
    times: &Mutex<Times>,
) -> Result<usize, String> {
    let edited = state & 1;
    let begin = |next: usize| {
        let mut t = times.lock().unwrap_or_else(|e| e.into_inner());
        t.push((next, Instant::now(), None));
    };
    let end = |old: usize| {
        let mut t = times.lock().unwrap_or_else(|e| e.into_inner());
        let n = t.len();
        for (s, _, to) in t.iter_mut().take(n - 1) {
            if *s == old && to.is_none() {
                *to = Some(Instant::now());
            }
        }
    };
    match kind % 4 {
        // edited, looked at by readers of the saved state, then saved
        0 | 1 => {
            for (c, p) in edits(1 - edited) {
                run_command(ep, c, p)?;
            }
            std::thread::sleep(o.change / 3);
            begin(state ^ 1);
            run_command(ep, "file.save", json!({"backup": false}))?;
            end(state);
            Ok(state ^ 1)
        }
        // edited, taken back, saved: the readers see no change
        2 => {
            for (c, p) in edits(1 - edited) {
                run_command(ep, c, p)?;
            }
            std::thread::sleep(o.change / 3);
            for _ in 0..2 {
                run_command(ep, "edit.undo", json!({}))?;
            }
            run_command(ep, "file.save", json!({"backup": false}))?;
            Ok(state)
        }
        _ => {
            begin(state ^ 2);
            refresh(o, ep, k, 1 - (state >> 1))?;
            end(state);
            Ok(state ^ 2)
        }
    }
}

/// Brings every report to `state` and saves it.
fn bring(o: &Opts, server: &Server, state: usize) -> Result<(), String> {
    for k in 0..REPORTS.len() {
        let ep = at(server, k);
        for (c, p) in edits(state & 1) {
            run_command(&ep, c, p)?;
        }
        run_command(&ep, "file.save", json!({"backup": false}))?;
        refresh(o, &ep, k, state >> 1)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The readers

/// The report reader `i` reads: two in five the first, then one in five each of the next two.
fn report_of(o: &Opts, i: usize) -> usize {
    match i * 10 / o.readers.max(1) {
        0..=3 => 0,
        4 | 5 => 1,
        6 | 7 => 2,
        _ => 3 + i % 2,
    }
}

fn identity(i: usize) -> (String, Option<&'static str>) {
    // by pairs, so each report has readers of every role
    match i / 2 % 5 {
        0 => (format!("plain-{i}"), None),
        1 => (format!("one-{i}"), Some("Region 1")),
        2 => (format!("two-{i}"), Some("Region 2")),
        3 => (format!("three-{i}"), Some("Region 3")),
        _ => (format!("own-{i}-r{}", 1 + i / 10 % 3), Some("Own region")),
    }
}

/// Whose answers `i`'s are: the report, the role, and the digit its name ends with.
fn class(o: &Opts, i: usize) -> String {
    let (name, role) = identity(i);
    let digit = name.chars().last().unwrap_or('0');
    // but in the last report, where a measure reads it, the name counts for the last role alone
    let digit = if report_of(o, i) == 4 || role == Some("Own region") {
        digit
    } else {
        '-'
    };
    format!("{} {} {digit}", report_of(o, i), role.unwrap_or("every row"))
}

fn regions(i: usize) -> Option<Vec<String>> {
    let (name, role) = identity(i);
    let of = |n: &str| format!("Region{n}");
    match role? {
        "Region 1" => Some(vec![of("1")]),
        "Region 2" => Some(vec![of("2")]),
        "Region 3" => Some(vec![of("3"), of("4")]),
        _ => Some(vec![of(name
            .get(name.len().saturating_sub(1)..)
            .unwrap_or_default())]),
    }
}

fn reader<'a>(
    o: &Opts,
    s: &Server,
    secrets: &[String],
    i: usize,
    stop: &'a AtomicBool,
    streams: &'a AtomicU64,
) -> Reader<'a> {
    Reader {
        ep: client::Endpoint {
            token: secrets.get(i + 1).cloned().unwrap_or_default(),
            ..at(s, report_of(o, i))
        },
        class: class(o, i),
        seen: Seen::default(),
        stop,
        streams,
        think: o.think,
        rng: splitmix(i as u64),
        regions: regions(i),
        path: Vec::new(),
    }
}

impl Reader<'_> {
    /// Asks question `q` over MCP; its rows, or its message.
    fn ask(&mut self, q: usize) -> Result<(), String> {
        let since = Instant::now();
        let query = QUESTIONS.get(q % QUESTIONS.len()).copied().unwrap_or_default();
        let args = json!({"name": "evaluate_dax_query", "arguments": {"query": query}});
        let r = client::mcp(&self.ep, "tools/call", args, false, true)?;
        self.look_for_hidden("MCP", query, &r);
        if matches!(r.status, 429 | 503) {
            *self.seen.refused.entry(format!("MCP {}", r.status)).or_default() += 1;
            return Ok(());
        }
        let m = r.message()?;
        let answer = match m.pointer("/result/structuredContent/results") {
            Some(rows) => rows.to_string(),
            None => m
                .pointer("/result/content/0/text")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("a question without an answer: {m}"))?
                .to_owned(),
        };
        self.seen.when.push((since, Instant::now()));
        self.seen.clicks.push(Vec::new());
        let key = (self.class.clone(), ASKED + q % QUESTIONS.len(), 0);
        self.seen.answers.push((key, hash(answer.as_bytes())));
        if self.think.is_zero() && std::env::var_os("BICRAFT_READERS_SHOW").is_some() {
            println!(
                "{} question {q}: {}",
                self.class,
                answer.chars().take(300).collect::<String>()
            );
        }
        Ok(())
    }

    /// The answer to the last of `clicks`, made one after the other since the opening.
    fn again(&mut self, clicks: &[Arc<str>]) -> Result<u64, String> {
        let (v, s) = self.open()?;
        let mut answer = s.answer;
        for click in clicks {
            let body: Value = serde_json::from_str(click).map_err(|e| e.to_string())?;
            answer = self.click(&v, &body)?.1;
        }
        self.send("POST", &format!("api/close?v={}", v.vid), &v.token, "{}")?;
        Ok(answer)
    }

    /// Asks a long question and leaves before its answer.
    fn leave(&mut self) -> Result<(), String> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "evaluate_dax_query", "arguments": {"query": HEAVY},
            "_meta": {"io.modelcontextprotocol/protocolVersion": client::PROTOCOL,
                      "io.modelcontextprotocol/clientCapabilities": {}}}})
        .to_string();
        let path = format!("/w/{}/mcp", self.ep.workspace);
        let headers = [
            ("Content-Type", "application/json"),
            ("Accept", "application/json, text/event-stream"),
            ("MCP-Protocol-Version", client::PROTOCOL),
            ("Mcp-Method", "tools/call"),
            ("Mcp-Name", "evaluate_dax_query"),
        ];
        let head = client::head(&self.ep, "POST", &path, &headers, body.len(), true);
        let mut c = client::connect(self.ep.addr)?;
        c.write_all(format!("{head}\r\n{body}").as_bytes())
            .map_err(|e| e.to_string())?;
        // long enough, at times, for a change to come behind it
        self.rng = splitmix(self.rng);
        std::thread::sleep(Duration::from_millis(40 + self.rng % 2000));
        let _ = c.shutdown(Shutdown::Both);
        self.seen.vanished += 1;
        Ok(())
    }

    fn read_on(mut self, i: usize) -> Seen {
        self.pause();
        let mut k = i;
        while !self.stop.load(Ordering::Relaxed) {
            self.seen.visits += 1;
            let told = |r: Result<(), String>, seen: &mut Seen| {
                if let Err(e) = r
                    && !e.contains(super::STOPPED)
                {
                    let why = e.chars().take(200).collect();
                    *seen.failed.entry(why).or_default() += 1;
                }
            };
            let r = self.visit(k % VISITS, k % 5 == 4);
            told(r, &mut self.seen);
            for q in 0..3 {
                self.pause();
                let r = self.ask(k + 3 * q);
                told(r, &mut self.seen);
            }
            if k % 7 == 3 {
                let r = self.leave();
                told(r, &mut self.seen);
            }
            k += 1;
        }
        self.seen
    }
}

// ---------------------------------------------------------------------------------------------
// The run

struct Played {
    seen: Vec<(usize, Seen)>,
    times: Vec<Times>,
    changes: u64,
    refused_changes: BTreeMap<String, u64>,
    /// (seconds, MiB, threads), every ten seconds.
    memory: Vec<(u64, f64, u64)>,
    peak: f64,
    cores: f64,
}

fn play(o: &Opts, file: &Path, secrets: &[String]) -> Result<Played, String> {
    let server = start(o, &o.bin, file, secrets)?;
    bring(o, &server, 0)?;
    let pid = server.child.id();
    let t0 = Instant::now();
    let cpu = proc_cpu(&pid.to_string());
    let (stop, streams) = (AtomicBool::new(false), AtomicU64::new(0));
    let times: Vec<Mutex<Times>> = REPORTS.iter().map(|_| Mutex::new(vec![(0, t0, None)])).collect();
    let mut played = std::thread::scope(|sc| {
        let readers: Vec<_> = (0..o.readers)
            .map(|i| {
                let r = reader(o, &server, secrets, i, &stop, &streams);
                sc.spawn(move || (i, r.read_on(i)))
            })
            .collect();
        let editor = sc.spawn(|| {
            let (mut states, mut rng) = ([0usize; REPORTS.len()], splitmix(7));
            let (mut done, mut refused) = (0u64, BTreeMap::<String, u64>::new());
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(o.change);
                rng = splitmix(rng);
                let k = usize::try_from(rng % REPORTS.len() as u64).unwrap_or(0);
                let (Some(state), Some(times)) = (states.get_mut(k), times.get(k)) else {
                    continue;
                };
                match change(o, &at(&server, k), k, *state, rng >> 8, times) {
                    Ok(s) => {
                        *state = s;
                        done += 1;
                    }
                    // the report's state is not known any more
                    Err(e) => {
                        *refused.entry(e.chars().take(300).collect()).or_default() += 1;
                        break;
                    }
                }
            }
            (done, refused)
        });
        let (mut memory, mut peak) = (Vec::new(), 0f64);
        while t0.elapsed() < o.duration {
            std::thread::sleep(Duration::from_millis(100));
            let Some((mib, threads)) = proc_now(pid) else {
                break;
            };
            peak = peak.max(mib);
            let s = t0.elapsed().as_secs();
            if memory.last().is_none_or(|(at, _, _)| s >= at + 10) {
                memory.push((s, mib, threads));
            }
        }
        stop.store(true, Ordering::Relaxed);
        let (changes, refused_changes) = editor.join().unwrap_or_default();
        Played {
            seen: readers.into_iter().filter_map(|r| r.join().ok()).collect(),
            times: Vec::new(),
            changes,
            refused_changes,
            memory,
            peak,
            cores: 0.0,
        }
    });
    let used = proc_cpu(&pid.to_string()).zip(cpu).map(|(b, a)| b - a);
    played.cores = used.unwrap_or(0.0) / t0.elapsed().as_secs_f64();
    played.times = times
        .into_iter()
        .map(|t| t.into_inner().unwrap_or_else(|e| e.into_inner()))
        .collect();
    std::thread::sleep(Duration::from_secs(3));
    if let Some((mib, threads)) = proc_now(pid) {
        played.memory.push((t0.elapsed().as_secs(), mib, threads));
    }
    Ok(played)
}

/// A server just started over the reports in `state`, for a reader alone.
fn judge(o: &Opts, file: &Path, secrets: &[String], state: usize) -> Result<Server, String> {
    {
        let server = start(o, &o.bin, file, secrets)?;
        bring(o, &server, state)?;
    }
    start(o, &o.judge, file, secrets)
}

/// An answer that is not the visit's in any state asked: a reader who had picked what a change then took
/// away has clicks of its own.
struct Doubt {
    reader: usize,
    clicks: Vec<Arc<str>>,
    answer: u64,
    states: Vec<usize>,
    what: String,
}

/// The doubts that remain once a reader alone has made the same clicks.
fn settled(o: &Opts, file: &Path, secrets: &[String], mut doubts: Vec<Doubt>) -> Result<Vec<Doubt>, String> {
    for state in 0..STATES {
        if !doubts.iter().any(|d| d.states.contains(&state)) {
            continue;
        }
        let server = judge(o, file, secrets, state)?;
        let (stop, streams) = (AtomicBool::new(false), AtomicU64::new(0));
        let mut left = Vec::new();
        for d in doubts {
            let mut r = reader(o, &server, secrets, d.reader, &stop, &streams);
            if !d.states.contains(&state) || r.again(&d.clicks)? != d.answer {
                left.push(d);
            }
        }
        doubts = left;
    }
    Ok(doubts)
}

/// What each reader gets alone, by state.
fn alone(
    o: &Opts,
    file: &Path,
    secrets: &[String],
    wanted: &HashSet<(String, usize)>,
) -> Result<HashMap<usize, Answers>, String> {
    let mut all = HashMap::new();
    for state in 0..STATES {
        let server = judge(o, file, secrets, state)?;
        let (stop, streams) = (AtomicBool::new(false), AtomicU64::new(0));
        let mut answers = Answers::new();
        let mut asked: Vec<_> = wanted.iter().collect();
        asked.sort_unstable();
        for (c, k) in asked {
            let i = (0..o.readers)
                .find(|i| class(o, *i) == *c)
                .ok_or("no such reader")?;
            let mut r = reader(o, &server, secrets, i, &stop, &streams);
            r.think = Duration::ZERO;
            let done = match k.checked_sub(ASKED) {
                Some(q) => r.ask(q),
                None => r.visit(*k, false),
            };
            done.map_err(|e| format!("a reader alone: {c}, {k}: {e}"))?;
            answers.extend(r.seen.answers);
        }
        all.insert(state, answers);
        eprintln!("readers: state {state} asked alone");
    }
    Ok(all)
}

pub(super) fn cmd(args: &[String]) -> Result<(), String> {
    let o = parse(args)?;
    prepare(&o)?;
    let scratch = bicraft_env::scratch::Scratch::new("readers-mixed")
        .map_err(|e| format!("a temporary folder: {e}"))?;
    let (secrets, file) = tokens(&o.bin, (0..o.readers).map(|i| identity(i).0), scratch.path())?;
    let played = play(&o, &file, &secrets)?;
    let count = |f: fn(&Seen) -> u64| played.seen.iter().map(|(_, s)| f(s)).sum::<u64>();
    let merged = |f: fn(&Seen) -> &BTreeMap<String, u64>| {
        let mut all = BTreeMap::<String, u64>::new();
        for (why, n) in played.seen.iter().flat_map(|(_, s)| f(s)) {
            *all.entry(why.clone()).or_default() += n;
        }
        all
    };
    let mut kinds = BTreeMap::<String, Vec<u64>>::new();
    for (kind, micros) in played.seen.iter().flat_map(|(_, s)| &s.samples) {
        kinds
            .entry(format!("{kind:?}").to_lowercase())
            .or_default()
            .push(*micros);
    }
    let steps: Vec<Value> = kinds
        .into_iter()
        .map(|(kind, mut t)| {
            t.sort_unstable();
            json!({"kind": kind, "steps": t.len(), "p50_ms": percentile(&t, 50.0),
                   "p95_ms": percentile(&t, 95.0), "max_ms": percentile(&t, 100.0)})
        })
        .collect();
    let leaked: Vec<&String> = played.seen.iter().flat_map(|(_, s)| &s.leaked).collect();
    let mut out = json!({
        "readers": o.readers, "seconds": o.duration.as_secs(), "visits": count(|s| s.visits),
        "left": count(|s| s.vanished), "changes": played.changes,
        "changes_failed": played.refused_changes, "steps": steps,
        "refused": merged(|s| &s.refused), "failed": merged(|s| &s.failed),
        "hidden_names": leaked.len(), "hidden_first": leaked.iter().take(10).collect::<Vec<_>>(),
        "peak_mib": played.peak, "cores": played.cores, "memory": played.memory,
    });
    let mut brief = out.clone();
    if let Some(m) = brief.as_object_mut() {
        m.remove("memory");
    }
    println!("{brief:#}");
    let wanted = played
        .seen
        .iter()
        .flat_map(|(_, s)| s.answers.iter().map(|((c, k, _), _)| (c.clone(), *k)))
        .collect();
    let alone = alone(&o, &file, &secrets, &wanted)?;
    let (mut same, mut different) = (0u64, BTreeMap::<String, u64>::new());
    let mut doubts = Vec::new();
    for (i, s) in &played.seen {
        let Some(times) = played.times.get(report_of(&o, *i)) else {
            continue;
        };
        for (((key, answer), (asked, received)), clicks) in s.answers.iter().zip(&s.when).zip(&s.clicks) {
            let states: Vec<usize> = times
                .iter()
                .filter(|(_, from, to)| from <= received && to.is_none_or(|t| t >= *asked))
                .map(|x| x.0)
                .collect();
            let right = |s: &usize| alone.get(s).and_then(|a| a.get(key)) == Some(answer);
            if states.iter().any(right) {
                same += 1;
            } else {
                let other: Vec<usize> = (0..STATES).filter(|s| right(s)).collect();
                let (c, k, step) = key;
                let what = format!("report {c}, visit {k}, step {step}: {states:?} asked, {other:?} given");
                doubts.push(Doubt {
                    reader: *i,
                    clicks: clicks.clone(),
                    answer: *answer,
                    states,
                    what,
                });
            }
        }
    }
    let doubted = doubts.len() as u64;
    let doubts = settled(&o, &file, &secrets, doubts)?;
    same += doubted - doubts.len() as u64;
    println!("answers judged by the same clicks made again: {doubted}");
    for d in doubts {
        *different.entry(d.what).or_default() += 1;
    }
    let wrong: u64 = different.values().sum();
    // how much the states tell: answers that are not the same in all of them
    let told = |key: &(String, usize, usize)| {
        let each: HashSet<_> = alone.values().filter_map(|a| a.get(key)).collect();
        each.len()
    };
    let keys: HashSet<_> = alone.values().flat_map(|a| a.keys()).collect();
    let mut apart = [0u64; STATES + 1];
    for key in &keys {
        if let Some(n) = apart.get_mut(told(key)) {
            *n += 1;
        }
    }
    println!("questions by how many answers the {STATES} states give: {apart:?}");
    println!("answers: {same} as when asked alone, {wrong} not");
    for (what, n) in different.iter().take(40) {
        println!("    {n} x {what}");
    }
    out["answers"] = json!({"same_as_alone": same, "clicked_again": doubted, "different": different});
    if let Some(p) = &o.json {
        std::fs::write(p, format!("{out:#}")).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    if wrong > 0 || !leaked.is_empty() || !played.refused_changes.is_empty() {
        return Err("an answer, a hidden name or a change went wrong".into());
    }
    Ok(())
}
