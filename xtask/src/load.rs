//! `cargo xtask load`: a load test of `bicraft-cli serve` (docs/server/web-deployment.md, "Load tests").
//! Role: measure http memory (cli)
//!
//! A fresh server per tier, on a temporary root holding one workspace with a copy of one of the
//! repository's own test models (by default the layout oracle's `visuals` project), API tokens
//! made by `bicraft-cli serve token create` (one per client) and a role grant. Each of N client
//! threads opens a viewer page of its own, then runs a fixed mix of requests until the tier's
//! time is up: viewer snapshots (`api/state`), slicer interactions (`api/interact`), a visual's
//! query (`visual.export_data` over MCP), a DAX query and the tool list. A 503 is counted and the
//! client waits as `Retry-After` says (at most `--backoff-cap-ms`), as a polite client would.
//! Reported per tier: throughput, latency percentiles (all requests and per kind), errors by
//! status, and the server's peak memory and thread count (from `/proc`, Linux; peak working set
//! on Windows).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::deploy::client::{self, Endpoint, Response};

const USAGE: &str = "\
usage: cargo xtask load --bin BICRAFT [--clients 1,8,32,128] [--duration SECS] [--warmup SECS]
                        [--listen ADDR] [--project DIR --file NAME] [--mix state=3,interact=1,...]
                        [--query DAX] [--backoff-cap-ms MS] [--server-arg ARG]... [--json OUT]

  --bin          the bicraft-cli binary to load (a release build)
  --clients      client counts, one tier each, a fresh server per tier (default 1,8,32,128)
  --duration     measured seconds per tier (default 30)
  --warmup       seconds of load before the measurement starts (default 3)
  --listen       the server's address (default 127.0.0.1:0)
  --project      a folder copied into the workspace (default: the layout oracle's visuals project,
                 crates/engine/tests/fixtures/layout-oracle/visuals/legacy) and --file the file
                 opened in it (default visuals.pbip)
  --mix          weights of the request kinds (default state=3,interact=1,visual=2,dax=2,list=1):
                 state     GET  …/view/api/state      (the viewer's snapshot of its page)
                 interact  POST …/view/api/interact   (toggle a slicer value, when the page has one)
                 visual    tools/call run_command visual.export_data (one visual's query)
                 dax       tools/call evaluate_dax_query (--query)
                 list      tools/call-less tools/list
  --query        the DAX query of `dax` (default: Sales[Amount] summed by Sales[Region])
  --backoff-cap-ms  longest wait after a 503 (default 1000; Retry-After is in seconds)
  --server-arg   one more argument for `bicraft-cli serve` (repeatable), e.g. --server-arg=--queue
";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    State,
    Interact,
    Visual,
    Dax,
    List,
}

impl Kind {
    const ALL: [Kind; 5] = [Kind::State, Kind::Interact, Kind::Visual, Kind::Dax, Kind::List];

    fn name(self) -> &'static str {
        match self {
            Kind::State => "state",
            Kind::Interact => "interact",
            Kind::Visual => "visual",
            Kind::Dax => "dax",
            Kind::List => "list",
        }
    }
}

struct Opts {
    bin: PathBuf,
    clients: Vec<usize>,
    duration: Duration,
    warmup: Duration,
    listen: String,
    project: PathBuf,
    file: String,
    mix: Vec<(Kind, u32)>,
    query: String,
    backoff_cap: Duration,
    server_args: Vec<String>,
    json: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        bin: PathBuf::new(),
        clients: vec![1, 8, 32, 128],
        duration: Duration::from_secs(30),
        warmup: Duration::from_secs(3),
        listen: "127.0.0.1:0".into(),
        project: crate::root().join("crates/engine/tests/fixtures/layout-oracle/visuals/legacy"),
        file: "visuals.pbip".into(),
        mix: vec![
            (Kind::State, 3),
            (Kind::Interact, 1),
            (Kind::Visual, 2),
            (Kind::Dax, 2),
            (Kind::List, 1),
        ],
        query: "EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"Total\", SUM(Sales[Amount]))".into(),
        backoff_cap: Duration::from_millis(1000),
        server_args: Vec::new(),
        json: None,
    };
    let mut it = args.iter();
    let secs = |v: &str| -> Result<Duration, String> {
        v.parse::<u64>()
            .map(Duration::from_secs)
            .map_err(|_| format!("not a number of seconds: {v}"))
    };
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v)),
            _ => (a.as_str(), None),
        };
        let mut val = || -> Result<String, String> {
            match inline {
                Some(v) => Ok(v.to_owned()),
                None => it
                    .next()
                    .cloned()
                    .ok_or(format!("{flag} needs a value\n\n{USAGE}")),
            }
        };
        match flag {
            "--bin" => o.bin = PathBuf::from(val()?),
            "--clients" => {
                o.clients = val()?
                    .split(',')
                    .map(|n| n.trim().parse::<usize>().ok().filter(|n| (1..=4096).contains(n)))
                    .collect::<Option<_>>()
                    .ok_or("--clients: numbers from 1 to 4096, comma-separated")?;
            }
            "--duration" => o.duration = secs(&val()?)?,
            "--warmup" => o.warmup = secs(&val()?)?,
            "--listen" => o.listen = val()?,
            "--project" => o.project = PathBuf::from(val()?),
            "--file" => o.file = val()?,
            "--query" => o.query = val()?,
            "--json" => o.json = Some(PathBuf::from(val()?)),
            "--server-arg" => o.server_args.push(val()?),
            "--backoff-cap-ms" => {
                let v = val()?;
                o.backoff_cap =
                    Duration::from_millis(v.parse().map_err(|_| format!("--backoff-cap-ms: {v}"))?);
            }
            "--mix" => {
                let mut mix = Vec::new();
                for part in val()?.split(',') {
                    let (k, w) = part.split_once('=').ok_or(format!("--mix: `{part}`"))?;
                    let kind = Kind::ALL
                        .into_iter()
                        .find(|x| x.name() == k.trim())
                        .ok_or(format!("--mix: unknown kind `{k}`"))?;
                    let w: u32 = w.trim().parse().map_err(|_| format!("--mix: `{part}`"))?;
                    if w > 0 {
                        mix.push((kind, w.min(100)));
                    }
                }
                if mix.is_empty() {
                    return Err("--mix: no kind with a weight".into());
                }
                o.mix = mix;
            }
            "-h" | "--help" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument `{other}`\n\n{USAGE}")),
        }
    }
    if o.bin.as_os_str().is_empty() {
        return Err(format!("--bin is required\n\n{USAGE}"));
    }
    if o.duration.is_zero() {
        return Err("--duration must be at least 1".into());
    }
    Ok(o)
}

/// The workspace's name under the server root.
const WORKSPACE: &str = "load";

fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    for e in std::fs::read_dir(from).map_err(|e| format!("{}: {e}", from.display()))? {
        let e = e.map_err(|e| e.to_string())?;
        let (src, dst) = (e.path(), to.join(e.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst).map_err(|e| format!("{}: {e}", src.display()))?;
        }
    }
    Ok(())
}

/// A running `bicraft-cli serve`; killed on drop.
struct Server {
    child: Child,
    addr: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn start(o: &Opts, root: &Path, tokens: &Path) -> Result<Server, String> {
    let mut c = Command::new(&o.bin);
    c.args(["serve", "--root"])
        .arg(root)
        .args(["--listen", &o.listen, "--api-tokens"])
        .arg(tokens)
        .args(["--grant", &format!("role:load={WORKSPACE}")])
        .args(&o.server_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    for (k, _) in std::env::vars_os() {
        let k = k.to_string_lossy().into_owned();
        if k.starts_with("BICRAFT_") {
            c.env_remove(k);
        }
    }
    let mut child = c.spawn().map_err(|e| format!("{}: {e}", o.bin.display()))?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if let Some(i) = line.find("http://") {
                let addr = line
                    .get(i + 7..)
                    .unwrap_or_default()
                    .split('/')
                    .next()
                    .unwrap_or_default();
                let _ = tx.send(Ok(addr.to_owned()));
            } else {
                // the server's own messages (warnings, a refusal to start)
                eprintln!("server: {line}");
                if line.contains("error") {
                    let _ = tx.send(Err(line));
                }
            }
        }
    });
    let addr = match rx.recv_timeout(Duration::from_secs(30)) {
        Ok(Ok(a)) => a,
        Ok(Err(e)) => return Err(format!("bicraft-cli serve: {e}")),
        Err(_) => return Err("bicraft-cli serve printed no endpoint".into()),
    };
    Ok(Server { child, addr })
}

/// What one request gave: `None` when it succeeded, else its error class.
type Outcome = Option<String>;

/// A failed request's class: its status, and for a 503 which cap answered (the accept thread's
/// connection caps write `busy`; a full workspace queue is JSON-RPC error -31001).
pub(crate) fn status_class(r: &Response) -> String {
    if r.status != 503 {
        return format!("HTTP {}", r.status);
    }
    let text = r.text();
    let why = if text.starts_with("busy") {
        "connection cap"
    } else if text.contains("-31001") {
        "workspace queue"
    } else {
        "other"
    };
    format!("HTTP 503 ({why})")
}

fn tool_outcome(r: &Response) -> Outcome {
    if r.status != 200 {
        return Some(status_class(r));
    }
    match r.message() {
        Ok(m) if m.pointer("/result/isError") == Some(&Value::Bool(true)) => Some("tool error".into()),
        Ok(m) if m.get("result").is_some() => None,
        Ok(_) => Some("JSON-RPC error".into()),
        Err(_) => Some("bad response".into()),
    }
}

/// One client's viewer page.
struct View {
    vid: String,
    token: String,
}

/// What the setup learned from the first snapshot.
#[derive(Clone)]
struct Targets {
    /// A slicer (page, visual) and two values to toggle.
    slicer: Option<(String, String, Vec<Value>)>,
    /// A visual with data (page, visual), for `visual.export_data`.
    visual: Option<(String, String)>,
}

pub(crate) fn meta(html: &str, name: &str) -> Option<String> {
    let needle = format!(r#"<meta name="{name}" content=""#);
    let at = html.find(&needle)? + needle.len();
    html.get(at..)?.split('"').next().map(str::to_owned)
}

fn open_view(ep: &Endpoint) -> Result<View, String> {
    let r = client::request(
        ep,
        "GET",
        &format!("/w/{WORKSPACE}/view/?ui=html"),
        &[],
        b"",
        true,
    )?;
    if r.status != 200 {
        return Err(format!("viewer page: HTTP {} {}", r.status, r.text()));
    }
    let html = r.text();
    match (
        meta(&html, "bicraft-view-id"),
        meta(&html, "bicraft-interact-token"),
    ) {
        (Some(vid), Some(token)) => Ok(View { vid, token }),
        _ => Err("viewer page without a view id or interaction token".into()),
    }
}

fn state(ep: &Endpoint, v: &View) -> Result<Response, String> {
    let path = format!("/w/{WORKSPACE}/view/api/state?v={}", v.vid);
    client::request(ep, "GET", &path, &[], b"", true)
}

fn targets(ep: &Endpoint, v: &View) -> Result<Targets, String> {
    // the first snapshot may come before the visuals' data
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let r = state(ep, v)?;
        if r.status != 200 {
            return Err(format!("viewer state: HTTP {} {}", r.status, r.text()));
        }
        let snap: Value = serde_json::from_slice(&r.body).map_err(|e| format!("viewer state: {e}"))?;
        let mut t = Targets {
            slicer: None,
            visual: None,
        };
        for page in snap
            .pointer("/report/pages")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let pname = page.get("name").and_then(Value::as_str).unwrap_or_default();
            for vis in page
                .get("visuals")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let vname = vis.get("name").and_then(Value::as_str).unwrap_or_default();
                let Some(rows) = vis.pointer("/data/rows").and_then(Value::as_array) else {
                    continue;
                };
                let firsts: Vec<Value> = rows.iter().filter_map(|r| r.get(0).cloned()).take(2).collect();
                if vis.get("type").and_then(Value::as_str) == Some("slicer") {
                    if t.slicer.is_none() && !firsts.is_empty() {
                        t.slicer = Some((pname.into(), vname.into(), firsts));
                    }
                } else if t.visual.is_none() && !rows.is_empty() {
                    t.visual = Some((pname.into(), vname.into()));
                }
            }
        }
        if t.visual.is_some() || Instant::now() > deadline {
            return Ok(t);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Runs one request of `kind`; `step` varies the slicer value.
fn run(
    kind: Kind,
    ep: &Endpoint,
    v: &View,
    t: &Targets,
    query: &str,
    step: usize,
) -> Result<(Outcome, Option<Duration>), String> {
    let r = match kind {
        Kind::State => {
            let r = state(ep, v)?;
            let o = (r.status != 200).then(|| status_class(&r));
            return Ok((o, retry_after(&r)));
        }
        Kind::Interact => {
            let Some((page, visual, values)) = &t.slicer else {
                return Ok((Some("no slicer".into()), None));
            };
            let value = values
                .get(step % values.len().max(1))
                .cloned()
                .unwrap_or(Value::Null);
            let body = json!({"action": "slicer_toggle", "page": page, "visual": visual, "value": value})
                .to_string();
            let path = format!("/w/{WORKSPACE}/view/api/interact?v={}", v.vid);
            let r = client::request(
                ep,
                "POST",
                &path,
                &[
                    ("Content-Type", "application/json"),
                    ("X-Bicraft-Token", &v.token),
                ],
                body.as_bytes(),
                true,
            )?;
            let o = if r.status != 200 {
                Some(status_class(&r))
            } else {
                let ok = serde_json::from_slice::<Value>(&r.body)
                    .ok()
                    .and_then(|b| b.get("ok").and_then(Value::as_bool));
                (ok != Some(true)).then(|| "interaction refused".to_owned())
            };
            return Ok((o, retry_after(&r)));
        }
        Kind::Visual => {
            let Some((page, visual)) = &t.visual else {
                return Ok((Some("no visual".into()), None));
            };
            let args = json!({"command": "visual.export_data", "params": {"page": page, "visual": visual}});
            client::mcp(
                ep,
                "tools/call",
                json!({"name": "run_command", "arguments": args}),
                false,
                true,
            )?
        }
        Kind::Dax => client::mcp(
            ep,
            "tools/call",
            json!({"name": "evaluate_dax_query", "arguments": {"query": query}}),
            false,
            true,
        )?,
        Kind::List => client::mcp(ep, "tools/list", json!({}), false, true)?,
    };
    Ok((tool_outcome(&r), retry_after(&r)))
}

fn retry_after(r: &Response) -> Option<Duration> {
    (r.status == 503 || r.status == 429).then(|| {
        Duration::from_secs(
            r.header("retry-after")
                .and_then(|v| v.trim().parse::<u64>().ok())
                .unwrap_or(1),
        )
    })
}

/// One timed request.
struct Sample {
    kind: Kind,
    micros: u64,
    outcome: Outcome,
}

/// The server's memory and threads from `/proc` (Linux): (VmRSS MiB, Threads).
pub(crate) fn proc_now(pid: u32) -> Option<(f64, u64)> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let field = |name: &str| {
        s.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
    };
    Some((field("VmRSS:")? as f64 / 1024.0, field("Threads:")?))
}

/// CPU seconds a process used so far, from `/proc/<pid>/stat` (Linux; user + system time in
/// clock ticks of 1/100 s, the kernel's `USER_HZ` on every Linux architecture BIcraft builds for).
pub(crate) fn proc_cpu(pid: &str) -> Option<f64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = s.get(s.rfind(')')? + 1..)?;
    let f: Vec<&str> = rest.split_whitespace().collect();
    let ticks = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
    Some(ticks as f64 / 100.0)
}

pub(crate) fn percentile(sorted: &[u64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = ((p / 100.0) * sorted.len() as f64).ceil() as usize;
    let i = rank.clamp(1, sorted.len()) - 1;
    sorted.get(i).copied().unwrap_or(0) as f64 / 1000.0
}

fn tier(o: &Opts, n: usize, root: &Path, tokens: &[String], tokens_file: &Path) -> Result<Value, String> {
    let server = start(o, root, tokens_file)?;
    let addr = server.addr.parse().map_err(|e| format!("{}: {e}", server.addr))?;
    let ep = |i: usize| Endpoint {
        addr,
        host: server.addr.clone(),
        token: tokens.get(i).cloned().unwrap_or_default(),
        workspace: WORKSPACE.into(),
    };
    let first = ep(0);
    let opened = client::call(&first, "open_file", json!({"path": o.file}), false)?;
    if opened.get("isError") == Some(&Value::Bool(true)) {
        return Err(format!("open_file {}: {opened}", o.file));
    }
    let v0 = open_view(&first)?;
    let t = targets(&first, &v0)?;
    let idle = proc_now(server.child.id());

    // the request sequence, spread so clients do not all send the same kind at once
    let seq: Vec<Kind> = o
        .mix
        .iter()
        .flat_map(|(k, w)| std::iter::repeat_n(*k, *w as usize))
        .collect();
    let start = Instant::now();
    let measure_from = start + o.warmup;
    let end = measure_from + o.duration;
    let samples = Mutex::new(Vec::<Sample>::new());
    let setup_errors = Mutex::new(Vec::<String>::new());
    let done = AtomicBool::new(false);
    let peak = Mutex::new((0.0f64, 0u64));
    let pid = server.child.id();
    // CPU seconds of the server and of this generator at the start and the end of the measurement
    let cpu = Mutex::new((None::<(f64, f64)>, None::<(f64, f64)>));
    let cpu_now = || Some((proc_cpu(&pid.to_string())?, proc_cpu("self")?));
    std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                if let Some((rss, th)) = proc_now(pid) {
                    let mut p = peak.lock().unwrap_or_else(|e| e.into_inner());
                    p.0 = p.0.max(rss);
                    p.1 = p.1.max(th);
                }
                let now = Instant::now();
                if now >= measure_from && now <= end {
                    let mut c = cpu.lock().unwrap_or_else(|e| e.into_inner());
                    if c.0.is_none() {
                        c.0 = cpu_now();
                    }
                    c.1 = cpu_now();
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        });
        let workers: Vec<_> = (0..n)
            .map(|i| {
                let (ep, seq, t, samples, setup_errors) = (ep(i), &seq, &t, &samples, &setup_errors);
                s.spawn(move || {
                    // a page of its own (retried: the first ones may meet the caps)
                    let view = loop {
                        match open_view(&ep) {
                            Ok(v) => break v,
                            Err(e) if Instant::now() > end => {
                                setup_errors.lock().unwrap_or_else(|p| p.into_inner()).push(e);
                                return;
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(200)),
                        }
                    };
                    let mut mine = Vec::new();
                    let mut k = i * 7;
                    while Instant::now() < end {
                        let kind = seq.get(k % seq.len().max(1)).copied().unwrap_or(Kind::List);
                        let t0 = Instant::now();
                        let (outcome, wait) = match run(kind, &ep, &view, t, &o.query, k / seq.len().max(1)) {
                            Ok(x) => x,
                            Err(e) => (Some(io_class(&e)), None),
                        };
                        if t0 >= measure_from {
                            mine.push(Sample {
                                kind,
                                micros: u64::try_from(t0.elapsed().as_micros()).unwrap_or(u64::MAX),
                                outcome,
                            });
                        }
                        if let Some(w) = wait {
                            std::thread::sleep(w.min(o.backoff_cap));
                        }
                        k = k.wrapping_add(1);
                    }
                    samples.lock().unwrap_or_else(|p| p.into_inner()).extend(mine);
                })
            })
            .collect();
        for w in workers {
            let _ = w.join();
        }
        done.store(true, Ordering::Relaxed);
    });
    let hwm = crate::conc_bench::peak_mib(&server.child);
    drop(server);

    let samples = samples.into_inner().unwrap_or_else(|p| p.into_inner());
    let secs = o.duration.as_secs_f64();
    let mut errors: BTreeMap<String, u64> = BTreeMap::new();
    let mut all: Vec<u64> = Vec::new();
    let mut ok_all: Vec<u64> = Vec::new();
    let mut per: BTreeMap<Kind, (Vec<u64>, u64)> = BTreeMap::new();
    for s in &samples {
        all.push(s.micros);
        let e = per.entry(s.kind).or_default();
        match &s.outcome {
            None => {
                ok_all.push(s.micros);
                e.0.push(s.micros);
            }
            Some(class) => {
                *errors.entry(class.clone()).or_default() += 1;
                e.1 += 1;
            }
        }
    }
    for e in setup_errors.into_inner().unwrap_or_else(|p| p.into_inner()) {
        *errors.entry(format!("setup: {}", io_class(&e))).or_default() += 1;
    }
    all.sort_unstable();
    ok_all.sort_unstable();
    let kinds: Vec<Value> = per
        .iter_mut()
        .map(|(k, (lat, errs))| {
            lat.sort_unstable();
            json!({"kind": k.name(), "ok": lat.len(), "errors": errs,
                   "p50_ms": percentile(lat, 50.0), "p95_ms": percentile(lat, 95.0),
                   "p99_ms": percentile(lat, 99.0)})
        })
        .collect();
    let (peak_rss, peak_threads) = *peak.lock().unwrap_or_else(|e| e.into_inner());
    // cores busy on average over the measurement (`None` off Linux)
    let (server_cores, client_cores) = match *cpu.lock().unwrap_or_else(|e| e.into_inner()) {
        (Some(a), Some(b)) => (Some((b.0 - a.0) / secs), Some((b.1 - a.1) / secs)),
        _ => (None, None),
    };
    Ok(json!({
        "clients": n,
        "seconds": secs,
        "requests": all.len(),
        "ok": ok_all.len(),
        "throughput_ok_per_s": ok_all.len() as f64 / secs,
        "p50_ms": percentile(&ok_all, 50.0),
        "p95_ms": percentile(&ok_all, 95.0),
        "p99_ms": percentile(&ok_all, 99.0),
        "errors": errors,
        "kinds": kinds,
        "idle_rss_mib": idle.map(|x| x.0),
        "peak_rss_mib": hwm.or((peak_rss > 0.0).then_some(peak_rss)),
        "peak_threads": (peak_threads > 0).then_some(peak_threads),
        "server_cores": server_cores,
        "client_cores": client_cores,
        "targets": {"slicer": t.slicer.as_ref().map(|s| &s.1), "visual": t.visual.as_ref().map(|v| &v.1)},
    }))
}

/// A short class for a client-side failure (connect refused, reset, timeout).
pub(crate) fn io_class(e: &str) -> String {
    let lower = e.to_ascii_lowercase();
    for (needle, class) in [
        ("refused", "io: connection refused"),
        ("reset", "io: connection reset"),
        ("timed out", "io: timeout"),
        ("address not available", "io: no local port"),
        ("cannot assign", "io: no local port"),
        ("no response head", "io: closed without a response"),
        // the server answered (a connection cap's 503) and closed before the body was sent
        ("broken pipe", "io: closed before the body was sent"),
    ] {
        if lower.contains(needle) {
            return class.into();
        }
    }
    format!("io: {}", e.chars().take(60).collect::<String>())
}

fn print_tier(r: &Value) {
    let cores = |k: &str| {
        r.get(k)
            .and_then(Value::as_f64)
            .map_or("n/a".to_owned(), |c| format!("{c:.2}"))
    };
    let f = |k: &str| r.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let mem = |k: &str| {
        r.get(k)
            .and_then(Value::as_f64)
            .map_or("n/a".to_owned(), |m| format!("{m:.0} MiB"))
    };
    println!(
        "clients {:>4}: {:>7.1} ok/s  p50 {:>7.1} ms  p95 {:>7.1} ms  p99 {:>7.1} ms  memory {} -> peak {}  threads peak {}  cores server {} client {}",
        r.get("clients").and_then(Value::as_u64).unwrap_or(0),
        f("throughput_ok_per_s"),
        f("p50_ms"),
        f("p95_ms"),
        f("p99_ms"),
        mem("idle_rss_mib"),
        mem("peak_rss_mib"),
        r.get("peak_threads")
            .and_then(Value::as_u64)
            .map_or("n/a".into(), |t| t.to_string()),
        cores("server_cores"),
        cores("client_cores"),
    );
    for k in r.get("kinds").and_then(Value::as_array).into_iter().flatten() {
        let g = |n: &str| k.get(n).and_then(Value::as_f64).unwrap_or(0.0);
        println!(
            "    {:<9} ok {:>7}  errors {:>6}  p50 {:>7.1}  p95 {:>7.1}  p99 {:>7.1} ms",
            k.get("kind").and_then(Value::as_str).unwrap_or("?"),
            g("ok"),
            g("errors"),
            g("p50_ms"),
            g("p95_ms"),
            g("p99_ms"),
        );
    }
    if let Some(errs) = r
        .get("errors")
        .and_then(Value::as_object)
        .filter(|e| !e.is_empty())
    {
        let list: Vec<String> = errs.iter().map(|(k, v)| format!("{k}: {v}")).collect();
        println!("    errors by status: {}", list.join(", "));
    }
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let o = parse(args)?;
    if !o.project.join(&o.file).is_file() {
        return Err(format!("{}: no such file", o.project.join(&o.file).display()));
    }
    let scratch = std::env::temp_dir().join(format!("bicraft-load-{}", std::process::id()));
    let result = run_all(&o, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let tiers = result?;
    if let Some(path) = &o.json {
        let doc = json!({"bin": o.bin.display().to_string(), "file": o.file, "tiers": tiers});
        std::fs::write(path, serde_json::to_string_pretty(&doc).unwrap_or_default())
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

fn run_all(o: &Opts, scratch: &Path) -> Result<Vec<Value>, String> {
    let most = o.clients.iter().copied().max().unwrap_or(1);
    eprintln!("load: making {most} API tokens");
    let mut tokens = Vec::with_capacity(most);
    let mut entries = Vec::with_capacity(most);
    for i in 0..most {
        let out = Command::new(&o.bin)
            .args([
                "serve",
                "token",
                "create",
                "--name",
                &format!("load-{i}"),
                "--role",
                "load",
            ])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("{}: {e}", o.bin.display()))?;
        let text = String::from_utf8_lossy(&out.stdout);
        let token = text.lines().find_map(|l| l.strip_prefix("token: "));
        let entry = text
            .lines()
            .find_map(|l| l.strip_prefix("entry: "))
            .and_then(|e| serde_json::from_str::<Value>(e).ok());
        match (token, entry) {
            (Some(t), Some(e)) => {
                tokens.push(t.to_owned());
                entries.push(e);
            }
            _ => {
                return Err(format!(
                    "serve token create: {}",
                    String::from_utf8_lossy(&out.stderr)
                ));
            }
        }
    }
    std::fs::create_dir_all(scratch).map_err(|e| format!("{}: {e}", scratch.display()))?;
    let tokens_file = scratch.join("tokens.json");
    std::fs::write(&tokens_file, json!({"tokens": entries}).to_string())
        .map_err(|e| format!("{}: {e}", tokens_file.display()))?;
    let mut tiers = Vec::new();
    for &n in &o.clients {
        // a fresh root per tier: nothing saved or cached by the tier before
        let root = scratch.join(format!("root-{n}"));
        copy_dir(&o.project, &root.join(WORKSPACE))?;
        eprintln!(
            "load: {n} client(s), {} s warm-up, {} s measured",
            o.warmup.as_secs(),
            o.duration.as_secs()
        );
        let r = tier(o, n, &root, &tokens, &tokens_file)?;
        print_tier(&r);
        tiers.push(r);
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(tiers)
}
