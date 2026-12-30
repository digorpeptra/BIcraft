//! `cargo xtask open-bench shared`: one engine asked by several at once, as people who open the same report do
//! (oracles/open-bench/METHOD.md, "Several users at once").
//!
//! For each drawn model, the texts of SQL are tried and every answer compared, one engine alone ([`super::whole`]).
//! Then one engine after the other holds the data in one process and is asked for a fixed time by 1, 4 and
//! 16 askers, each going through the same questions in an order of its own. This program is every asker, on one
//! connection of the machine for each: `bicraft-cli serve` over HTTP, the others behind `shared.py`. An answer is
//! compared, once its wait is over, with the one the engine gave alone.
//!
//! Role: measure query session (cli)

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Barrier;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::grand::LIMIT;
use super::unseen::{self, Plan, Question, Tried, Verdict, folded, time_text};
use super::whole::{Alone, Piece, Spent, Whole, answer, forget_peak};
use super::{BASE, BICRAFT, CACHED, label, mb, rows_of};
use crate::deploy::client::{self, Endpoint};
use crate::engine_bench::{Mcp, eval_params, median, peak_rss, read_json, str_of, write};
use crate::engine_unseen::models::{self, Rng};
use crate::engine_unseen::sql::Dialect;
use crate::load::proc_cpu;

/// The askers of a run, unless `--askers` says others.
pub const ASKERS: [usize; 3] = [1, 4, 16];

/// How long the question that asks for nothing is asked.
const NOTHING: Duration = Duration::from_secs(3);

/// The workspace of BIcraft's server.
const WORKSPACE: &str = "bench";

pub struct Shared {
    pub whole: Whole,
    pub askers: Vec<usize>,
    pub time: Duration,
    /// An earlier `bicraft-cli`, in the rivals' place: the two take turns, their servers beside each other.
    pub before: Option<PathBuf>,
}

/// A question as one engine is asked it, and what it answered alone.
struct Text {
    id: String,
    text: String,
    right: Option<Value>,
}

/// The questions as each engine is asked them.
type Texts = BTreeMap<&'static str, Vec<Text>>;

/// How an answer ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    Right,
    /// Not the answer the engine gave alone.
    Other,
    Refused,
}

/// One answer: seconds waited, those the engine says it took, and whether it came within the time.
#[derive(Debug, Clone, Copy)]
struct Wait {
    seconds: f64,
    engine: f64,
    end: End,
    within: bool,
}

/// An engine's process, and what its askers need.
struct Door {
    child: Child,
    own: Option<(Endpoint, Vec<String>)>,
    port: u16,
}

impl Drop for Door {
    fn drop(&mut self) {
        // (it may have ended already)
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The connection of one asker.
enum Line {
    Own(Endpoint),
    Rival(TcpStream, BufReader<TcpStream>),
}

impl Line {
    /// One question: the wait to the last byte of its answer, the engine's own seconds, its rows.
    fn ask(&mut self, text: &str) -> (f64, f64, Result<Value, String>) {
        let t = Instant::now();
        match self {
            Line::Own(ep) => {
                let ms = 1000.0 * LIMIT;
                let params = eval_params(text, ms as u64);
                let asked = json!({"name": "run_command", "arguments": {"command": "dax.evaluate", "params": params}});
                let came = client::mcp(ep, "tools/call", asked, false, !ep.token.is_empty());
                let waited = t.elapsed().as_secs_f64();
                let read = || -> Result<Value, String> {
                    let came = came?;
                    if came.status != 200 {
                        return Err(format!("HTTP {}: {}", came.status, came.text()));
                    }
                    let mut said = came.message()?;
                    let result = said.get_mut("result").map_or(Value::Null, Value::take);
                    if result["isError"] == true {
                        let why = result.pointer("/content/0/text").and_then(Value::as_str);
                        return Err(why.unwrap_or("refused").to_string());
                    }
                    Ok(result["structuredContent"].clone())
                };
                match read() {
                    Ok(v) => {
                        let engine = v["elapsed_ms"].as_f64().unwrap_or(0.0) / 1000.0;
                        (waited, engine, Ok(folded(rows_of(&v))))
                    }
                    Err(e) => (waited, 0.0, Err(e)),
                }
            }
            Line::Rival(write, read) => {
                let mut line = String::new();
                let sent =
                    writeln!(write, "{}", json!({"sql": text})).and_then(|()| read.read_line(&mut line));
                let waited = t.elapsed().as_secs_f64();
                let said = match sent {
                    Ok(0) => Err("the process ended".to_string()),
                    Ok(_) => serde_json::from_str::<Value>(&line).map_err(|e| e.to_string()),
                    Err(e) => Err(e.to_string()),
                };
                match said {
                    Ok(mut v) => match v["error"].as_str() {
                        Some(e) => (waited, 0.0, Err(e.to_string())),
                        None => {
                            let rows = v.get_mut("rows").map_or(Value::Null, Value::take);
                            (waited, v["s"].as_f64().unwrap_or(0.0), Ok(folded(rows)))
                        }
                    },
                    Err(e) => (waited, 0.0, Err(e)),
                }
            }
        }
    }
}

/// The question written so that nothing is kept of its answer: a query with a table of its own works in a store of its
/// own, empty at first and dropped with it, where another leaves the grouped scans it made for the next one.
/// `dax.clear_cache`, which does it for one asker, waits until nobody asks.
fn kept_apart(dax: &str) -> String {
    // (the questions of the real sets go to the next line after it)
    let own = dax
        .strip_prefix("DEFINE")
        .filter(|r| r.starts_with(char::is_whitespace));
    let rest = own.map_or(dax, str::trim_start);
    format!("DEFINE TABLE __Apart = ROW(\"x\", 1) {rest}")
}

/// The places of `n` questions in the order of one asker.
fn order(seed: u64, kind: &str, asker: usize, n: usize) -> Vec<usize> {
    let mut all: Vec<usize> = (0..n).collect();
    Rng::of(seed, &format!("asker {kind} {asker}")).shuffle(&mut all);
    all
}

/// What `askers` askers got in `time`.
struct Went {
    waits: Vec<Wait>,
    /// Processors the engine kept busy, and those of the askers.
    cores: f64,
    asking: f64,
    peak_mb: f64,
    /// Whose questions and why: what was refused or differed.
    wrong: BTreeMap<String, String>,
    askers: usize,
    asked: usize,
    time: f64,
}

impl Went {
    /// The same askers' `other` run, as one of the two times together.
    fn and(mut self, other: Went) -> Went {
        let mean = |a: f64, b: f64| (a * self.time + b * other.time) / (self.time + other.time).max(1e-9);
        self.cores = mean(self.cores, other.cores);
        self.asking = mean(self.asking, other.asking);
        self.peak_mb = self.peak_mb.max(other.peak_mb);
        self.time += other.time;
        self.waits.extend(other.waits);
        self.wrong.extend(other.wrong);
        self
    }

    fn said(&self) -> Value {
        let of = |end: End| self.waits.iter().filter(move |w| w.end == end);
        let within = of(End::Right).filter(|w| w.within).count();
        // (a refusal counts as the longest wait allowed, however soon it came)
        let mut waits: Vec<f64> = of(End::Right).map(|w| w.seconds).collect();
        waits.extend(of(End::Refused).map(|_| LIMIT));
        waits.sort_by(f64::total_cmp);
        let waited: f64 = of(End::Right).map(|w| w.seconds).sum();
        let engine: f64 = of(End::Right).map(|w| w.engine).sum();
        json!({
            "askers": self.askers, "answers": waits.len(), "within": within,
            "per_s": within as f64 / self.time, "p50_s": rank(&waits, 0.5), "p95_s": rank(&waits, 0.95),
            "longest_s": waits.last(), "peak_mb": self.peak_mb, "cores": self.cores, "asking_cores": self.asking,
            "in_engine": engine / waited.max(1e-9), "refused": of(End::Refused).count(), "other": of(End::Other).count(),
            "past_limit": waits.iter().filter(|w| **w > LIMIT).count(), "wrong": self.wrong,
            "passes": self.waits.len() as f64 / (self.askers * self.asked).max(1) as f64,
        })
    }
}

/// The wait that this share of the answers did not pass.
fn rank(sorted: &[f64], share: f64) -> Option<f64> {
    let at = (share * sorted.len() as f64).ceil() as usize;
    sorted.get(at.max(1) - 1).copied()
}

impl Door {
    /// The server of `bin` over a file of the bench.
    fn own(plan: &Plan, bin: &Path, pbix: &Path, root: &Path, askers: usize) -> Result<Door, String> {
        let space = root.join(WORKSPACE);
        std::fs::create_dir_all(&space).map_err(|e| format!("{}: {e}", space.display()))?;
        std::fs::copy(pbix, space.join("bench.pbix")).map_err(|e| format!("{}: {e}", pbix.display()))?;
        // each asker is somebody: one caller's questions never take every place of the server
        let (mut secrets, mut entries) = (Vec::new(), Vec::new());
        for i in 0..=askers {
            let mut c = Command::new(bin);
            c.args(["serve", "token", "create", "--name", &format!("a{i}")]);
            let out = c.output().map_err(|e| e.to_string())?;
            let text = String::from_utf8_lossy(&out.stdout).into_owned();
            let part = |k: &str| text.lines().find_map(|l| l.strip_prefix(k));
            let (Some(token), Some(entry)) = (part("token: "), part("entry: ")) else {
                return Err("serve token create said no token".into());
            };
            secrets.push(token.to_string());
            entries.push(serde_json::from_str::<Value>(entry).map_err(|e| e.to_string())?);
        }
        let file = root.join("tokens.json");
        write(&file, &json!({"tokens": entries}).to_string())?;
        let mut c = Command::new(bin);
        c.args(["serve", "--listen", "127.0.0.1:0", "--root"]).arg(root);
        c.arg("--api-tokens").arg(&file);
        c.args(["--queue", "128", "--max-connections", "256"]);
        c.args(["--max-connections-per-address", "256"]);
        for i in 0..=askers {
            let how = if i == 0 { "--grant" } else { "--reader-grant" };
            c.args([how, &format!("token:a{i}={WORKSPACE}")]);
        }
        c.env("BICRAFT_AGGREGATIONS", "0");
        c.env("BICRAFT_SCAN_THREADS", plan.threads.to_string());
        c.stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let mut child = c.spawn().map_err(|e| format!("{}: {e}", bin.display()))?;
        let mut said = BufReader::new(child.stderr.take().ok_or("no output")?).lines();
        let host = said
            .by_ref()
            .map_while(Result::ok)
            .find_map(|l| Some(l.split_once("http://")?.1.split('/').next()?.to_string()))
            .ok_or("bicraft-cli serve printed no address")?;
        std::thread::spawn(move || said.map_while(Result::ok).for_each(drop));
        let ep = Endpoint {
            addr: host.parse().map_err(|e| format!("{host}: {e}"))?,
            host,
            token: secrets.first().cloned().unwrap_or_default(),
            workspace: WORKSPACE.into(),
        };
        let door = Door {
            child,
            own: Some((ep.clone(), secrets)),
            port: 0,
        };
        let opened = client::call(&ep, "open_file", json!({"path": "bench.pbix"}), false)?;
        if opened["isError"] == true {
            return Err(format!("open_file: {opened}"));
        }
        Ok(door)
    }

    fn rival(plan: &Plan, dir: &Path, of: Dialect) -> Result<Door, String> {
        let mut c = Command::new(&plan.python);
        c.arg(plan.scripts.join("shared.py")).arg(of.name()).arg(dir);
        c.env("BENCH_THREADS", plan.threads.to_string());
        c.current_dir(dir);
        let mut child = c.stdout(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let out = child.stdout.take().ok_or("no output")?;
        let mut door = Door {
            child,
            own: None,
            port: 0,
        };
        let mut line = String::new();
        BufReader::new(out)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        let said: Value = serde_json::from_str(&line).map_err(|_| format!("{}: not loaded", of.name()))?;
        door.port = said["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .ok_or("no port")?;
        Ok(door)
    }

    /// The connection of asker `i`.
    fn line(&self, i: usize) -> Result<Line, String> {
        if let Some((ep, secrets)) = &self.own {
            let token = secrets.get(i + 1).cloned().ok_or("no such asker")?;
            return Ok(Line::Own(Endpoint { token, ..ep.clone() }));
        }
        let s = TcpStream::connect(("127.0.0.1", self.port)).map_err(|e| e.to_string())?;
        s.set_nodelay(true).map_err(|e| e.to_string())?;
        // (an engine that never answers does not hold the bench)
        s.set_read_timeout(Some(Duration::from_secs(240)))
            .map_err(|e| e.to_string())?;
        let read = BufReader::new(s.try_clone().map_err(|e| e.to_string())?);
        Ok(Line::Rival(s, read))
    }

    /// Every question once, by nobody's clock: the columns are read and the threads are there.
    fn once(&self, texts: &[Text]) -> Result<(), String> {
        let mut line = self.line(0)?;
        texts.iter().for_each(|q| drop(line.ask(&q.text)));
        Ok(())
    }

    /// `askers` askers for `time`, each through `texts` in the order `turn` gives it.
    fn go(
        &self,
        texts: &[Text],
        askers: usize,
        time: Duration,
        turn: impl Fn(usize) -> Vec<usize> + Sync,
    ) -> Result<Went, String> {
        let lines: Vec<Line> = (0..askers).map(|i| self.line(i)).collect::<Result<_, _>>()?;
        let pid = self.child.id();
        forget_peak(pid)?;
        let used = || (proc_cpu(&pid.to_string()), proc_cpu("self"));
        let gate = Barrier::new(askers + 1);
        let (gate, turn) = (&gate, &turn);
        let (all, before, after, took) = std::thread::scope(|s| {
            let work = |(i, mut line): (usize, Line)| {
                let order = turn(i);
                let (mut waits, mut wrong) = (Vec::new(), BTreeMap::new());
                gate.wait();
                let start = Instant::now();
                for at in order.iter().cycle() {
                    if start.elapsed() >= time {
                        break;
                    }
                    let Some(q) = texts.get(*at) else {
                        break;
                    };
                    let (seconds, engine, rows) = line.ask(&q.text);
                    let within = start.elapsed() <= time;
                    let end = match (&rows, &q.right) {
                        (Err(e), _) => {
                            wrong.insert(q.id.clone(), e.chars().take(200).collect::<String>());
                            End::Refused
                        }
                        (Ok(_), None) => End::Right,
                        (Ok(rows), Some(right)) if same(right, rows) => End::Right,
                        _ => {
                            wrong.insert(q.id.clone(), "another answer than alone".to_string());
                            End::Other
                        }
                    };
                    waits.push(Wait {
                        seconds,
                        engine,
                        end,
                        within,
                    });
                }
                (waits, wrong)
            };
            let all: Vec<_> = lines
                .into_iter()
                .enumerate()
                .map(|x| s.spawn(move || work(x)))
                .collect();
            let before = used();
            gate.wait();
            let start = Instant::now();
            let all: Vec<_> = all.into_iter().map(|h| h.join()).collect();
            (all, before, used(), start.elapsed().as_secs_f64())
        });
        let mut went = Went {
            waits: Vec::new(),
            cores: 0.0,
            asking: 0.0,
            peak_mb: peak_rss(pid).map_or(0.0, mb),
            wrong: BTreeMap::new(),
            askers,
            asked: texts.len(),
            time: time.as_secs_f64(),
        };
        for one in all {
            let (waits, wrong) = one.map_err(|_| "an asker stopped")?;
            went.waits.extend(waits);
            went.wrong.extend(wrong);
        }
        let share = |a: Option<f64>, b: Option<f64>| a.zip(b).map_or(0.0, |(a, b)| (b - a) / took);
        went.cores = share(before.0, after.0);
        went.asking = share(before.1, after.1);
        Ok(went)
    }
}

/// Whether an answer is the one given alone (two orders of rows of equal values are).
fn same(alone: &Value, now: &Value) -> bool {
    unseen::compared(alone, now) != Verdict::Different
}

impl Shared {
    pub fn run(&self) -> Result<PathBuf, String> {
        let plan = &self.whole.plan;
        let folder = if self.before.is_some() {
            "shared-before"
        } else {
            "shared"
        };
        let out = plan.work.join(folder).join(self.whole.name());
        std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        let kinds = self.whole.kinds();
        let file = |kind: &str| out.join(format!("{kind}.json"));
        let left: Vec<&str> = kinds.iter().copied().filter(|k| !file(k).is_file()).collect();
        self.whole.make(&left)?;
        for kind in left {
            let begun = Instant::now();
            let mut said = self.model(&self.whole.piece(kind)?)?;
            said["about"] = self.whole.about.clone();
            said["about"]["seconds"] = json!(self.time.as_secs_f64());
            said["took_s"] = json!(begun.elapsed().as_secs_f64());
            let text = serde_json::to_string_pretty(&said).map_err(|e| e.to_string())?;
            write(&file(kind), &text)?;
            eprintln!(
                "{} {kind}, several askers: {:.0} s",
                self.whole.name(),
                begun.elapsed().as_secs_f64()
            );
        }
        Ok(out)
    }

    /// Every engine's text of every question that counts, and the questions that do not.
    fn texts(&self, p: &Piece) -> Result<(Texts, Vec<String>), String> {
        let whole = &self.whole;
        write(
            &p.dir.join("load.json"),
            &Value::Array(p.load.clone()).to_string(),
        )?;
        let rivals = whole.plan.rivals.iter().copied();
        // DuckDB last: it settles the answers cut at other rows
        let mut order: Vec<Option<Dialect>> = vec![None];
        if self.before.is_none() {
            order.extend(rivals.filter(|d| *d != Dialect::DuckDb).map(Some));
            order.push(Some(Dialect::DuckDb));
        }
        let (mut engines, mut duck): (Vec<Alone>, _) = (Vec::new(), None);
        for of in order {
            let (alone, process) = whole.alone(p, of, &mut Spent::default());
            engines.push(alone);
            match process {
                Some(s) if of == Some(Dialect::DuckDb) => duck = Some(s),
                Some(s) => s.close(),
                None => {}
            }
        }
        whole.compare(p, &mut engines, duck.as_mut())?;
        if let Some(s) = duck {
            s.close();
        }
        let mut texts = Texts::new();
        let mut left_out = Vec::new();
        for (i, q) in p.asked.iter().enumerate() {
            let why = engines
                .iter()
                .find_map(|e| Some((e.name, not_compared(q, e, i)?)));
            if let Some((name, why)) = why {
                left_out.push(format!("{} ({}): {}: {why}", q.id, q.kind, label(name)));
                continue;
            }
            for e in &engines {
                let tried = e.tried.get(i).map_or(&[][..], Vec::as_slice);
                let right = tried.iter().filter(|t| t.right());
                let best = right
                    .min_by(|a, b| a.seconds.total_cmp(&b.seconds))
                    .or(tried.first());
                let form = best.map_or(0, |t| t.form);
                let text = match e.of {
                    None => q.dax.clone(),
                    Some(d) => {
                        let forms = q.sql.get(&d).and_then(|t| t.as_ref().ok());
                        forms
                            .and_then(|f| f.all.get(form))
                            .cloned()
                            .ok_or("a question without a text")?
                    }
                };
                texts.entry(e.name).or_default().push(Text {
                    id: q.id.clone(),
                    text,
                    right: best.and_then(|t| t.first.get("rows").cloned()),
                });
            }
        }
        Ok((texts, left_out))
    }

    fn model(&self, p: &Piece) -> Result<Value, String> {
        let plan = &self.whole.plan;
        // (the questions of a real set are written: the askers' orders alone are drawn)
        let seed = match self.whole.of {
            super::whole::Of::Seed(seed) => seed,
            super::whole::Of::Real(_) => 0,
        };
        let (mut texts, left_out) = self.texts(p)?;
        let mut out =
            json!({"kind": p.kind, "traits": p.traits, "rows": self.whole.rows, "left_out": left_out});
        let own = texts.get(BICRAFT).map_or(&[][..], Vec::as_slice);
        out["questions"] = json!(own.iter().map(|t| &t.id).collect::<Vec<_>>());
        let apart: Vec<Text> = own
            .iter()
            .map(|t| Text {
                id: t.id.clone(),
                text: kept_apart(&t.text),
                right: t.right.clone(),
            })
            .collect();
        let own_count = own.len();
        let cached = texts.insert(BICRAFT, apart).unwrap_or_default();
        out["texts"] = json!(
            texts
                .iter()
                .map(|(n, t)| (*n, t.iter().map(|t| t.text.as_str()).collect::<Vec<_>>()))
                .collect::<BTreeMap<_, _>>()
        );
        let most = self.askers.iter().copied().max().unwrap_or(1);
        let root = p.dir.join("served");
        let pbix = p.dir.join("shared.pbix");
        let turn = |i: usize| order(seed, &p.kind, i, own_count);
        if let Some(before) = &self.before {
            let asked = texts.get(BICRAFT).map_or(&[][..], Vec::as_slice);
            out["apart"] = self.apart(p, asked, &cached)?;
            let doors = [(BASE, before.as_path()), (BICRAFT, plan.bin.as_path())];
            let mut open = Vec::new();
            for (name, bin) in doors {
                let door = Door::own(plan, bin, &pbix, &root.join(name), most)?;
                door.once(asked)?;
                open.push((name, door));
            }
            for (key, texts) in [("runs", asked), ("cached_runs", &cached)] {
                for n in &self.askers {
                    let mut went: [Option<Went>; 2] = [None, None];
                    // (each is first in one of the two halves)
                    for half in [[0, 1], [1, 0]] {
                        for at in half {
                            let (Some((_, door)), Some(all)) = (open.get(at), went.get_mut(at)) else {
                                continue;
                            };
                            let one = door.go(texts, *n, self.time / 2, turn)?;
                            *all = Some(match all.take() {
                                None => one,
                                Some(first) => first.and(one),
                            });
                        }
                    }
                    for ((name, _), went) in open.iter().zip(went.iter().flatten()) {
                        if out["engines"][name][key].is_null() {
                            out["engines"][name][key] = json!([]);
                        }
                        if let Some(runs) = out["engines"][name][key].as_array_mut() {
                            runs.push(went.said());
                        }
                    }
                }
            }
            drop(open);
            std::fs::remove_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
            std::fs::remove_file(&pbix).map_err(|e| format!("{}: {e}", pbix.display()))?;
            return Ok(out);
        }
        let mut names = vec![BICRAFT];
        names.extend(plan.rivals.iter().map(|d| d.name()));
        for name in names {
            let of = Dialect::ALL.into_iter().find(|d| d.name() == name);
            let asked = texts.get(name).map_or(&[][..], Vec::as_slice);
            let begun = match of {
                Some(d) => Door::rival(plan, &p.dir, d),
                None => {
                    out["apart"] = self.apart(p, asked, &cached)?;
                    Door::own(plan, &plan.bin, &pbix, &root, most)
                }
            };
            let door = match begun {
                Ok(d) => d,
                Err(e) => {
                    eprintln!("  {}: {name}: {e}", p.kind);
                    out["engines"][name] = json!({"error": e});
                    continue;
                }
            };
            let nothing = Text {
                id: "nothing".into(),
                text: if of.is_some() {
                    "SELECT 1 AS x".into()
                } else {
                    kept_apart("EVALUATE ROW(\"y\", 1)")
                },
                right: None,
            };
            door.once(asked)?;
            let mut runs = Vec::new();
            for n in &self.askers {
                runs.push(door.go(asked, *n, self.time, turn)?.said());
            }
            let idle = door.go(std::slice::from_ref(&nothing), most, NOTHING, |_| vec![0])?;
            out["engines"][name] = json!({"runs": runs, "nothing": idle.said()});
            if of.is_none() {
                let mut runs = Vec::new();
                for n in &self.askers {
                    runs.push(door.go(&cached, *n, self.time, turn)?.said());
                }
                out["engines"][CACHED] = json!({"runs": runs});
            }
            drop(door);
            if of.is_none() {
                std::fs::remove_dir_all(&root).map_err(|e| format!("{}: {e}", root.display()))?;
                std::fs::remove_file(&pbix).map_err(|e| format!("{}: {e}", pbix.display()))?;
            }
        }
        Ok(out)
    }

    /// The file BIcraft's server opens, made of the columns the questions read; then each question asked by one, alone,
    /// after `dax.clear_cache` and written so that nothing is kept: the two ways take the same time.
    fn apart(&self, p: &Piece, apart: &[Text], plain: &[Text]) -> Result<Value, String> {
        let env = [("BICRAFT_SCAN_THREADS", self.whole.plan.threads.to_string())];
        let mut m = Mcp::start_with(&self.whole.plan.bin, false, &env)?;
        unseen::run_commands(&mut m, &p.load)?;
        unseen::run_commands(&mut m, &models::save_commands(&p.dir, &p.dir.join("shared.pbix")))?;
        let (mut cleared, mut own) = (0.0, 0.0);
        let mut each = Vec::new();
        for (a, b) in apart.iter().zip(plain) {
            let (mut kept, mut empty) = (Vec::new(), Vec::new());
            for round in 0..4 {
                m.command("dax.clear_cache", json!({}))?.1?;
                let (s, _) = m.command("dax.evaluate", eval_params(&b.text, 30_000))?;
                let (t, _) = m.command("dax.evaluate", eval_params(&a.text, 30_000))?;
                if round > 0 {
                    empty.push(s);
                    kept.push(t);
                }
            }
            let (s, t) = (
                median(&empty).unwrap_or_default(),
                median(&kept).unwrap_or_default(),
            );
            cleared += s;
            own += t;
            each.push(json!([a.id, s, t]));
        }
        m.close();
        Ok(json!({"cleared_s": cleared, "apart_s": own, "each": each}))
    }
}

/// Why a question is in nobody's list for an engine: rule 11, or no text of it. One it refuses stays, and is
/// asked.
fn not_compared(q: &Question, e: &Alone, i: usize) -> Option<String> {
    if let Some(d) = e.of
        && let Some(Err(why)) = q.sql.get(&d)
    {
        return Some(format!("no text: {why}"));
    }
    let tried = e.tried.get(i)?;
    let different = |t: &Tried| t.verdict == Some(Verdict::Different);
    let answered = tried.iter().any(Tried::right);
    if e.of.is_none() && answer(tried).is_none() {
        // nothing to compare the others with
        return Some("no answer".into());
    }
    (!answered && tried.iter().any(different)).then(|| "another answer".into())
}

// ---------------------------------------------------------------------------------------------
// The report
// ---------------------------------------------------------------------------------------------

/// The tables of a folder of results.
pub fn report(dir: &Path) -> Result<String, String> {
    let read = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut files: Vec<PathBuf> = read.flatten().map(|f| f.path()).collect();
    files.retain(|f| f.extension().is_some_and(|e| e == "json"));
    files.sort();
    let models: Vec<Value> = files.iter().map(|f| read_json(f)).collect::<Result<_, _>>()?;
    let mut md = String::new();
    for m in &models {
        md.push_str(&table(m));
    }
    if let Some(m) = models.first() {
        let _ = writeln!(
            md,
            "Machine: {}, {} threads, {} GB. Versions: {}.",
            str_of(&m["about"], "cpu"),
            m["about"]["threads"],
            m["about"]["memory_gb"],
            m["about"]["versions"]
        );
    }
    Ok(md)
}

fn table(m: &Value) -> String {
    let mut md = format!(
        "### {}, {} M rows, {} questions, {} s\n\n{}.\n\n",
        str_of(m, "kind"),
        m["rows"].as_f64().unwrap_or(0.0) / 1e6,
        m["questions"].as_array().map_or(0, Vec::len),
        m["about"]["seconds"],
        str_of(m, "traits")
    );
    md.push_str(
        "| Askers | Engine | Answers a second | Median wait | 95th percentile | Longest | Peak memory | Processors | \
         Refused, other | Times through the list |\n|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|\n",
    );
    let engines = m["engines"].as_object().cloned().unwrap_or_default();
    let row = |md: &mut String, name: &str, r: &Value| {
        let time = |k: &str| r[k].as_f64().map_or("–".into(), time_text);
        let _ = writeln!(
            md,
            "| {} | {} | {:.1} | {} | {} | {} | {:.2} GB | {:.1} | {}, {} | {:.1} |",
            r["askers"],
            label(name),
            r["per_s"].as_f64().unwrap_or(0.0),
            time("p50_s"),
            time("p95_s"),
            time("longest_s"),
            r["peak_mb"].as_f64().unwrap_or(0.0) / 1024.0,
            r["cores"].as_f64().unwrap_or(0.0),
            r["refused"],
            r["other"],
            r["passes"].as_f64().unwrap_or(0.0),
        );
    };
    let counts = engines
        .values()
        .filter_map(|e| e["runs"].as_array().map(Vec::len));
    for i in 0..counts.max().unwrap_or(0) {
        for n in std::iter::once(BASE).chain(super::grand::ENGINES) {
            match engines.get(n) {
                Some(e) if e["runs"].is_array() => row(&mut md, n, &e["runs"][i]),
                Some(e) => {
                    let _ = writeln!(
                        md,
                        "| | {} | not loaded: {} |{}",
                        label(n),
                        str_of(e, "error"),
                        " |".repeat(7)
                    );
                }
                None => {}
            }
        }
    }
    md.push_str("\nWith its own cache of answers, in no total:\n\n| Askers | Engine | Answers a second | Median wait | 95th percentile | Longest | Peak memory | Processors | Refused, other | Times through the list |\n|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|\n");
    let runs = engines.get(CACHED).and_then(|e| e["runs"].as_array());
    for r in runs.into_iter().flatten() {
        row(&mut md, CACHED, r);
    }
    // (before and after: the two builds' own caches, by turns)
    let kept = |n: &str| engines.get(n).and_then(|e| e["cached_runs"].as_array()).cloned();
    if let (Some(before), Some(after)) = (kept(BASE), kept(BICRAFT)) {
        for (b, a) in before.iter().zip(&after) {
            row(&mut md, BASE, b);
            row(&mut md, BICRAFT, a);
        }
    }
    md.push_str("\nThe asking itself: a question that asks for nothing, from the most askers; then, while the real ones were asked, the processors the askers took and the share of the wait spent in the engine.\n\n| Engine | Answers a second | Median wait | Askers' processors | In the engine |\n|---|---:|---:|---:|---:|\n");
    for n in super::grand::ENGINES {
        let Some(e) = engines.get(n).filter(|e| e["nothing"].is_object()) else {
            continue;
        };
        let last = e["runs"].as_array().and_then(|r| r.last());
        let of = |k: &str| last.and_then(|r| r[k].as_f64()).unwrap_or(0.0);
        let _ = writeln!(
            md,
            "| {} | {:.0} | {} | {:.2} | {:.0} % |",
            label(n),
            e["nothing"]["per_s"].as_f64().unwrap_or(0.0),
            e["nothing"]["p50_s"].as_f64().map_or("–".into(), time_text),
            of("asking_cores"),
            100.0 * of("in_engine")
        );
    }
    let sum = |k: &str| m["apart"][k].as_f64().map_or("–".into(), time_text);
    let _ = writeln!(
        md,
        "\nEach question asked of BIcraft by one, medians added up: {} after `dax.clear_cache`, {} in the form that keeps nothing.\n",
        sum("cleared_s"),
        sum("apart_s")
    );
    for q in m["left_out"].as_array().into_iter().flatten() {
        let _ = writeln!(md, "- asked of nobody: {}.", q.as_str().unwrap_or(""));
    }
    for (n, e) in &engines {
        for r in e["runs"].as_array().into_iter().flatten() {
            for (id, why) in r["wrong"].as_object().into_iter().flatten() {
                let _ = writeln!(md, "- {} askers, {}: {id}: {why}.", r["askers"], label(n));
            }
        }
    }
    md.push('\n');
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    fn went(waits: Vec<Wait>) -> Value {
        Went {
            asked: waits.len(),
            waits,
            cores: 1.0,
            asking: 0.1,
            peak_mb: 1.0,
            wrong: BTreeMap::new(),
            askers: 1,
            time: 2.0,
        }
        .said()
    }

    /// Only right answers that came in time make the rate; a refusal is as long a wait as is allowed, and
    /// another answer is no answer.
    #[test]
    fn a_refusal_is_a_long_wait_and_another_answer_none() {
        let wait = |seconds: f64, end, within| Wait {
            seconds,
            engine: seconds / 2.0,
            end,
            within,
        };
        let said = went(vec![
            wait(0.1, End::Right, true),
            wait(0.2, End::Right, true),
            wait(0.3, End::Right, false),
            wait(0.001, End::Refused, true),
            wait(0.001, End::Other, true),
        ]);
        assert_eq!(said["per_s"], json!(1.0));
        assert_eq!(said["answers"], json!(4));
        assert_eq!(said["p50_s"], json!(0.2));
        assert_eq!(said["p95_s"], json!(LIMIT));
        assert_eq!(
            (said["refused"].clone(), said["other"].clone()),
            (json!(1), json!(1))
        );
    }

    /// Two askers meet the same questions in unlike orders, which the seed alone decides.
    #[test]
    fn each_asker_has_an_order_of_its_own() {
        let of = |asker| order(7, "ledger", asker, 30);
        assert_eq!(of(3), of(3));
        assert_ne!(of(3), of(4));
        let mut all = of(3);
        all.sort_unstable();
        assert_eq!(all, (0..30).collect::<Vec<_>>());
    }

    /// What a query defines stays defined, once, whatever it starts with.
    #[test]
    fn a_question_kept_apart_defines_its_table_beside_its_own() {
        for q in [
            "EVALUATE ROW(\"y\", 1)",
            "DEFINE VAR __F0 = 1 EVALUATE ROW(\"y\", __F0)",
            "DEFINE\n  VAR __F0 = 1\nEVALUATE ROW(\"y\", __F0)",
        ] {
            let apart = kept_apart(q);
            assert_eq!(apart.matches("DEFINE").count(), 1, "{apart}");
            assert!(
                apart.ends_with(q.trim_start_matches("DEFINE").trim_start()),
                "{apart}"
            );
        }
    }
}
