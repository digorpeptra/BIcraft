//! The part `unseen` of `cargo xtask open-bench`: the drawn models and questions of
//! `engine-bench unseen` ([`crate::engine_unseen`]) asked of BIcraft, DuckDB, Polars and DataFusion.
//!
//! For each model: its files are written and imported by BIcraft, and rewritten as typed Parquet for
//! the others; then every system holds the data in a process of its own, and each question is asked of
//! them by turns. The first run is not timed; its answers are compared, and a time counts only beside
//! an answer that is BIcraft's ([`Verdict`]). BIcraft forgets its kept answers before each timed run.
//! One JSON file for each model, so that a stopped run goes on where it ended.
//!
//! Role: measure query sql (cli)

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{BASE, BICRAFT, label, mb, rows_of, seconds};
use crate::engine_bench::{Mcp, eval_params, median, read_json, str_of, write};
use crate::engine_unseen::sql::{self, Dialect};
use crate::engine_unseen::{asks, build, models, path_of};

/// What to measure, and with what.
pub struct Plan {
    pub bin: PathBuf,
    pub python: PathBuf,
    pub scripts: PathBuf,
    pub work: PathBuf,
    pub seed: u64,
    pub runs: usize,
    pub threads: usize,
    pub only: Vec<String>,
    /// The engines BIcraft takes turns with; DuckDB is always one (it settles cut answers).
    pub rivals: Vec<Dialect>,
    pub timeout: Duration,
    pub keep: bool,
    /// The questions of dates ([`asks::dated`]) in the place of the others.
    pub dates: bool,
    /// An earlier `bicraft-cli`, timed beside.
    pub base: Option<PathBuf>,
    /// Bytes past which a process starts again before the next question.
    pub memory: u64,
}

/// The folder of the results of the questions of dates, before the number of threads.
const DATES: &str = "dates-t";

/// Columns loaded and rows warmed up for the first run of a rival.
const FIRST: Duration = Duration::from_secs(1_800);

/// Relative difference of two numbers that are the same but for the rounding of doubles.
const NEAR: f64 = 1e-9;
/// One of the last decimals of a fixed decimal number.
const HALF: f64 = 1.000_1e-4;
/// The same for an engine that rounds inside a function: counted, and said apart.
const ROUNDED: f64 = 1e-5;

/// The engines of `--rivals`, DuckDB first whatever the names say.
pub fn rivals(names: &str) -> Result<Vec<Dialect>, String> {
    let named: Vec<&str> = names.split(',').collect();
    if let Some(n) = named
        .iter()
        .find(|n| Dialect::ALL.iter().all(|d| d.name() != **n))
    {
        return Err(format!("--rivals: no engine `{n}`"));
    }
    let wanted = |d: &Dialect| *d == Dialect::DuckDb || named.contains(&d.name());
    Ok(Dialect::ALL.into_iter().filter(wanted).collect())
}

impl Plan {
    /// The folder of the results of a size.
    fn results(&self, rows: u64) -> PathBuf {
        let part = if self.dates {
            format!("{DATES}{}", self.threads)
        } else {
            "unseen".into()
        };
        self.work.join(part).join(format!("{rows}-{}", self.seed))
    }

    fn model(&self, kind: &str, rows: u64) -> Option<models::Model> {
        let m = models::model(kind, self.seed, rows)?;
        Some(if self.dates { models::with_weeks(m) } else { m })
    }

    fn questions(&self, m: &models::Model) -> Vec<Question> {
        questions(m, self.seed, self.dates)
    }

    pub fn run(&self, rows: u64) -> Result<(), String> {
        let out = self.results(rows);
        std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        for kind in models::KINDS {
            let file = out.join(format!("{kind}.json"));
            let wanted = self.only.is_empty() || self.only.iter().any(|k| k == kind);
            if !wanted || file.is_file() {
                continue;
            }
            let named = if self.dates { "dates" } else { "unseen" };
            let dir = self.work.join(format!("{named}-{kind}-{}-{rows}", self.seed));
            let start = Instant::now();
            let m = self.model(kind, rows).ok_or("unknown kind of model")?;
            let build_s = match self.files(&m, &dir) {
                Ok(s) => s,
                // the model counts against BIcraft: it is said, and the others go on
                Err(e) => {
                    eprintln!("{kind}, {rows} rows: not made: {e}");
                    let said: String = e.chars().take(600).collect();
                    let asked = self.questions(&m).len();
                    let none = json!({"kind": kind, "traits": m.traits, "error": said, "asked": asked,
                        "queries": []});
                    write(&file, &none.to_string())?;
                    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                    continue;
                }
            };
            let made = start.elapsed().as_secs_f64();
            let mut measured = self.measure(&m, &dir)?;
            measured["rows"] = json!(rows);
            measured["build_s"] = json!(build_s);
            measured["machine"] = super::machine();
            measured["version"] = json!(super::command_text(&self.bin, &["--version"]));
            let text = serde_json::to_string_pretty(&measured).map_err(|e| e.to_string())?;
            write(&file, &text)?;
            if !self.keep {
                std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            let all = start.elapsed().as_secs_f64();
            eprintln!("{kind}, {rows} rows: made in {made:.0} s, all in {all:.0} s");
        }
        Ok(())
    }

    /// The model's `.pbix` and Parquet files; its CSV files are removed.
    fn files(&self, m: &models::Model, dir: &Path) -> Result<Option<f64>, String> {
        if dir.join("bench.pbix").is_file() {
            return Ok(None);
        }
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        models::write_csv(m, dir, self.threads)?;
        write(&dir.join("tables.json"), &sql::tables(m).to_string())?;
        let mut c = Command::new(&self.python);
        c.arg(self.scripts.join("unseen.py")).arg("prepare").arg(dir);
        super::json_of(c, "unseen.py prepare")?;
        let commands = Value::Array(models::build_commands(m, dir, &dir.join("bench.pbix")));
        write(&dir.join("build.json"), &commands.to_string())?;
        build(&self.bin, dir).map(Some)
    }

    fn measure(&self, m: &models::Model, dir: &Path) -> Result<Value, String> {
        let asked = self.questions(m);
        // the columns some query reads: the rivals load no other
        let mut read: Vec<String> = Vec::new();
        for t in asked.iter().flat_map(|q| q.sql.values().flatten().flatten()) {
            let words = t.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
            let columns = words.filter(|w| w.starts_with('c') && w.contains('_'));
            read.extend(columns.map(str::to_string));
        }
        read.sort_unstable();
        read.dedup();
        write(&dir.join("columns.json"), &json!(read).to_string())?;

        let mut systems = vec![System::own(self, dir, BICRAFT)?];
        for d in &self.rivals {
            systems.push(System::rival(self, dir, *d)?);
        }
        if self.base.is_some() {
            systems.push(System::own(self, dir, BASE)?);
        }
        let mut all = Vec::new();
        let mut peaks: BTreeMap<&str, f64> = BTreeMap::new();
        for (i, q) in asked.iter().enumerate() {
            let mut one = json!({
                "id": q.id, "kind": q.kind.title(), "dax": q.dax,
                "rows_read": q.rows_read,
            });
            // a process that holds much memory gives it back between two questions, whoever's it is
            for s in &mut systems {
                let peak = peaks.entry(s.name()).or_default();
                *peak = peak.max(s.peak_mb().unwrap_or(0.0));
                if s.holds().is_some_and(|b| b > self.memory) {
                    s.restart(self, dir)?;
                }
            }
            one["systems"] = self.question(q, i, &mut systems)?;
            if let Some(System::Own { mcp, .. }) = systems.first_mut() {
                one["path"] = trace(mcp, q, self.timeout)?;
            }
            all.push(one);
        }
        let loads: BTreeMap<&str, Option<f64>> = systems.iter().map(|s| (s.name(), s.load_s())).collect();
        for s in &systems {
            let peak = peaks.entry(s.name()).or_default();
            *peak = peak.max(s.peak_mb().unwrap_or(0.0));
        }
        systems.into_iter().for_each(System::close);
        Ok(json!({
            "kind": m.kind, "traits": m.traits, "seed": self.seed, "queries": all, "peak_mb": peaks, "load_s": loads,
            "bytes": std::fs::metadata(dir.join("bench.pbix")).map_or(0, |f| f.len()),
        }))
    }

    /// One question: runs of each system that do not count, the answers compared, then the rounds.
    fn question(&self, q: &Question, turn: usize, systems: &mut [System]) -> Result<Value, String> {
        let mut out = json!({});
        let mut answers: Vec<Option<Value>> = Vec::new();
        let mut chosen: Vec<usize> = Vec::new();
        for s in systems.iter_mut() {
            let name = s.name();
            // two runs that do not count for everyone; where there are two texts, the faster one stays
            let mut best: Option<(f64, usize, Value)> = None;
            let mut tried: Vec<Value> = Vec::new();
            for form in 0..q.forms(s) {
                let first = s.ask(self, q, form, true)?;
                let failed = first.get("error").or(first.get("over_s")).is_some();
                let second = if failed {
                    first.clone()
                } else {
                    s.ask(self, q, form, false)?
                };
                let t = second["s"].as_f64().unwrap_or(f64::MAX);
                tried.push(second["s"].clone());
                if best.as_ref().is_none_or(|(known, ..)| t < *known) {
                    best = Some((t, form, first));
                }
            }
            let (_, form, first) = best.ok_or("no text")?;
            out[name]["tried_s"] = json!(tried);
            answers.push(first.get("rows").cloned());
            chosen.push(form);
            for k in ["error", "over_s"] {
                if let Some(v) = first.get(k) {
                    out[name][k] = v.clone();
                }
            }
            if let System::Rival { of, .. } = s
                && let Some(Ok(texts)) = q.sql.get(of)
            {
                out[name]["sql"] = json!(texts.get(form));
            }
        }
        let own = answers.first().cloned().flatten();
        let truncated = |rows: &Value| rows.as_array().is_some_and(|r| r.len() >= 502);
        for i in 1..systems.len() {
            let (Some(own), Some(Some(rows))) = (&own, answers.get(i)) else {
                continue;
            };
            let mut verdict = compared(own, rows);
            let fixed = q.rounded();
            if verdict == Verdict::Different && fixed && halves(own, rows) {
                verdict = Verdict::Halves;
            }
            if verdict == Verdict::Different && truncated(own) && truncated(rows) {
                // two orders of the same texts may cut the answer at other rows: each of them has to
                // be a row of the whole one
                let whole = |s: &mut [System], rows: &Value| match s.get_mut(1) {
                    Some(d) => d.all_rows_of(self, q, rows, fixed),
                    None => Ok(false),
                };
                if whole(systems, own)? && whole(systems, rows)? && same_values(q, own, rows) {
                    verdict = Verdict::Cut;
                }
            }
            let name = systems.get(i).map_or("", System::name);
            out[name]["answer"] = json!(verdict.word());
            if matches!(verdict, Verdict::Different | Verdict::Rounded | Verdict::Halves) {
                out[name]["differs"] = difference(own, rows);
            }
        }
        let mut runs: Vec<Vec<f64>> = systems.iter().map(|_| Vec::new()).collect();
        for round in 0..self.runs {
            for step in 0..systems.len() {
                let i = (turn + round + step) % systems.len();
                let (Some(s), Some(times)) = (systems.get_mut(i), runs.get_mut(i)) else {
                    continue;
                };
                let name = s.name();
                if out[name].get("error").is_some() || out[name].get("over_s").is_some() {
                    continue;
                }
                let form = chosen.get(i).copied().unwrap_or(0);
                let r = s.ask(self, q, form, false)?;
                for k in ["error", "over_s"] {
                    if let Some(v) = r.get(k) {
                        out[name][k] = v.clone();
                    }
                }
                times.extend(r["s"].as_f64());
            }
        }
        for (s, times) in systems.iter().zip(runs) {
            out[s.name()]["median_s"] = json!(median(&times));
            out[s.name()]["runs_s"] = json!(times);
        }
        Ok(out)
    }
}

/// A drawn question in every language.
struct Question {
    id: String,
    kind: asks::Kind,
    dax: String,
    /// The texts to try for each rival, or why there is none.
    sql: BTreeMap<Dialect, Result<Vec<String>, String>>,
    rows_read: u64,
}

impl Question {
    /// DuckDB's first text, which says what the answer's columns are.
    fn asked(&self) -> Option<&str> {
        self.sql
            .get(&Dialect::DuckDb)?
            .as_ref()
            .ok()?
            .first()
            .map(String::as_str)
    }

    /// How many texts a system has to choose from.
    fn forms(&self, s: &System) -> usize {
        match s {
            System::Own { .. } => 1,
            System::Rival { of, .. } => self.sql.get(of).map_or(1, |t| t.as_ref().map_or(1, Vec::len)),
        }
    }

    /// Whether its answer is rounded to the four decimals of a fixed decimal number.
    fn rounded(&self) -> bool {
        self.asked().is_some_and(|t| t.contains("ROUND("))
    }
}

fn questions(m: &models::Model, seed: u64, dates: bool) -> Vec<Question> {
    let drawn = if dates {
        asks::dated(m.kind, &m.views, seed)
    } else {
        asks::queries(m.kind, &m.views, seed)
    };
    let written = drawn.iter().enumerate().filter_map(|(i, (at, a))| {
        let v = m.views.get(*at)?;
        let texts = Dialect::ALL.iter().map(|d| (*d, sql::texts(m, *at, a, *d)));
        Some(Question {
            id: format!("{} {:02}", m.kind, i + 1),
            kind: a.kind,
            dax: asks::text(a, v),
            sql: texts.collect(),
            rows_read: asks::rows_read(a, v),
        })
    });
    written.collect()
}

// ---------------------------------------------------------------------------------------------
// The systems
// ---------------------------------------------------------------------------------------------

/// A process that holds the data.
enum System {
    Own {
        name: &'static str,
        mcp: Mcp,
        pbix: PathBuf,
    },
    Rival {
        of: Dialect,
        process: Rival,
        dir: PathBuf,
    },
}

struct Rival {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    peak_mb: Option<f64>,
    load_s: Option<f64>,
}

impl Rival {
    fn start(plan: &Plan, dir: &Path, of: Dialect) -> Result<Rival, String> {
        let mut c = Command::new(&plan.python);
        c.arg(plan.scripts.join("unseen.py"))
            .args(["serve", of.name()])
            .arg(dir);
        c.env("BENCH_THREADS", plan.threads.to_string());
        let c = c.stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = c.spawn().map_err(|e| format!("{}: {e}", of.name()))?;
        let stdin = child.stdin.take().ok_or("no input")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("no output")?);
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                if send.send(line).is_err() {
                    break;
                }
            }
        });
        let mut rival = Rival {
            child,
            stdin,
            lines,
            peak_mb: None,
            load_s: None,
        };
        let loaded = rival.answer(FIRST)?;
        let loaded = loaded.ok_or_else(|| format!("{}: loading took too long", of.name()))?;
        rival.load_s = loaded["load_s"].as_f64();
        Ok(rival)
    }

    /// Its next line; none when the time allowed is over.
    fn answer(&mut self, within: Duration) -> Result<Option<Value>, String> {
        match self.lines.recv_timeout(within) {
            Ok(line) => {
                let v: Value = serde_json::from_str(&line).map_err(|e| format!("a rival: {e}: {line}"))?;
                self.peak_mb = v["peak_mb"].as_f64().or(self.peak_mb);
                Ok(Some(v))
            }
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err("the process ended".into()),
        }
    }

    fn ask(&mut self, what: &Value, within: Duration) -> Result<Option<Value>, String> {
        writeln!(self.stdin, "{what}").map_err(|e| e.to_string())?;
        self.stdin.flush().map_err(|e| e.to_string())?;
        self.answer(within)
    }

    fn stop(&mut self) {
        // (it may have ended already)
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl System {
    fn own(plan: &Plan, dir: &Path, name: &'static str) -> Result<System, String> {
        let pbix = dir.join("bench.pbix");
        Ok(System::Own {
            name,
            mcp: opened(plan, &pbix, name)?,
            pbix,
        })
    }

    fn rival(plan: &Plan, dir: &Path, of: Dialect) -> Result<System, String> {
        let process = Rival::start(plan, dir, of)?;
        Ok(System::Rival {
            of,
            process,
            dir: dir.to_path_buf(),
        })
    }

    fn name(&self) -> &'static str {
        match self {
            System::Own { name, .. } => name,
            System::Rival { of, .. } => of.name(),
        }
    }

    fn peak_mb(&self) -> Option<f64> {
        match self {
            System::Own { mcp, .. } => mcp.peak_memory()["peak_working_set"].as_u64().map(mb),
            System::Rival { process, .. } => process.peak_mb,
        }
    }

    /// Seconds from its file to the data in memory; BIcraft reads each column when a query first
    /// asks for it.
    fn load_s(&self) -> Option<f64> {
        match self {
            System::Own { .. } => None,
            System::Rival { process, .. } => process.load_s,
        }
    }

    /// Bytes it holds now.
    fn holds(&self) -> Option<u64> {
        let pid = match self {
            System::Own { mcp, .. } => mcp.pid(),
            System::Rival { process, .. } => process.child.id(),
        };
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
        let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
        line.split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)
    }

    fn restart(&mut self, plan: &Plan, dir: &Path) -> Result<(), String> {
        let new = match self {
            System::Own { name, .. } => System::own(plan, dir, name)?,
            System::Rival { of, process, .. } => {
                process.stop();
                System::rival(plan, dir, *of)?
            }
        };
        std::mem::replace(self, new).close();
        Ok(())
    }

    fn close(self) {
        match self {
            System::Own { mcp, .. } => mcp.close(),
            System::Rival { mut process, .. } => process.stop(),
        }
    }

    /// One run: its seconds `s`, with its `rows` when asked; `over_s` when it was stopped, `error`.
    fn ask(&mut self, plan: &Plan, q: &Question, form: usize, rows: bool) -> Result<Value, String> {
        match self {
            System::Own { name, mcp, pbix } => {
                let run = |mcp: &mut Mcp| -> Result<(f64, Result<Value, String>), String> {
                    mcp.command("dax.clear_cache", json!({}))?.1?;
                    let ms = u64::try_from(plan.timeout.as_millis()).unwrap_or(u64::MAX);
                    mcp.command("dax.evaluate", eval_params(&q.dax, ms))
                };
                let mut done = run(mcp);
                if rows && matches!(&done, Ok((_, Err(_)))) {
                    // the first run reads the columns from the file: the time allowed is for the rest
                    done = run(mcp);
                }
                Ok(match done {
                    Ok((s, Ok(v))) if rows => json!({"s": s, "rows": folded(rows_of(&v))}),
                    Ok((s, Ok(_))) => json!({"s": s}),
                    Ok((s, Err(e))) if e.contains("more than its budget") => json!({"over_s": s}),
                    Ok((_, Err(e))) => json!({"error": e}),
                    Err(e) => {
                        *mcp = opened(plan, pbix, name)?;
                        json!({"error": format!("the engine stopped: {e}")})
                    }
                })
            }
            System::Rival { of, process, dir } => {
                let text = match q.sql.get(of) {
                    Some(Ok(t)) => t.get(form).ok_or("no such text")?,
                    Some(Err(e)) => return Ok(json!({"error": format!("no text: {e}")})),
                    None => return Ok(json!({"error": "no text"})),
                };
                let said = process.ask(&json!({"op": "run", "sql": text, "rows": rows}), plan.timeout);
                Ok(match said {
                    Ok(Some(mut v)) => {
                        let answer = v.get_mut("rows").map(Value::take);
                        if let Some(rows) = answer {
                            v["rows"] = folded(rows);
                        }
                        v
                    }
                    other => {
                        // no library stops a query in all its forms: the process starts again
                        process.stop();
                        *process = Rival::start(plan, dir, *of)?;
                        match other {
                            Ok(_) => json!({"over_s": plan.timeout.as_secs_f64()}),
                            Err(e) => json!({"error": e}),
                        }
                    }
                })
            }
        }
    }

    /// Whether every one of `rows` is in the answer that shows them all (DuckDB's), a few of them but
    /// for a half when the answer is one of `fixed` decimals.
    fn all_rows_of(&mut self, plan: &Plan, q: &Question, rows: &Value, fixed: bool) -> Result<bool, String> {
        let (System::Rival { process, .. }, Some(text)) = (self, q.asked()) else {
            return Ok(false);
        };
        let keys = keys_of(text);
        let count = rows.as_array().map_or(0, Vec::len);
        let mut found = |least: f64| -> Result<usize, String> {
            let near = widest(rows).into_iter().skip(keys).map(|w| (w * NEAR).max(least));
            let near: Vec<f64> = near.collect();
            let asked = json!({"op": "check", "sql": text, "keys": keys, "rows": rows, "near": near});
            let said = process.ask(&asked, plan.timeout.saturating_mul(10))?;
            if let Some(e) = said.as_ref().and_then(|v| v.get("error")) {
                eprintln!("  {}: not checked: {e}", q.id);
            }
            let found = said.and_then(|v| v["found"].as_u64()).unwrap_or(0);
            usize::try_from(found).map_err(|e| e.to_string())
        };
        let exact = found(0.0)?;
        Ok(exact == count || (fixed && most(exact, count) && found(HALF)? == count))
    }
}

fn opened(plan: &Plan, pbix: &Path, name: &str) -> Result<Mcp, String> {
    let earlier = plan.base.as_ref().filter(|_| name == BASE);
    let env = [("BICRAFT_SCAN_THREADS", plan.threads.to_string())];
    let mut m = Mcp::start_with(earlier.unwrap_or(&plan.bin), false, &env)?;
    let (_, opened) = m.command("file.open", json!({"path": pbix.display().to_string()}))?;
    opened.map_err(|e| format!("file.open: {e}"))?;
    Ok(m)
}

/// How BIcraft's engine answered, from its trace.
fn trace(mcp: &mut Mcp, q: &Question, timeout: Duration) -> Result<Value, String> {
    mcp.command("dax.clear_cache", json!({}))?.1?;
    let mut asked = eval_params(&q.dax, u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX));
    asked["detail"] = json!(true);
    let said = mcp.command("dax.evaluate", asked)?.1.ok();
    Ok(said
        .as_ref()
        .and_then(|v| v.get("detail"))
        .map(path_of)
        .unwrap_or_default())
}

// ---------------------------------------------------------------------------------------------
// The answers
// ---------------------------------------------------------------------------------------------

/// A rival's answer beside BIcraft's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Same,
    /// The same rows, those of nearly equal values in another order.
    Ties,
    /// Both rows of the whole answer, cut by another order of its texts.
    Cut,
    /// The same but for the last of four decimals on a few rows: an exact half that a floating-point
    /// number holds a little under.
    Halves,
    /// The same but for the sixth digit: an engine that rounds inside a function.
    Rounded,
    Different,
}

impl Verdict {
    fn word(self) -> &'static str {
        match self {
            Verdict::Same => "same",
            Verdict::Ties => "same but for the order of ties",
            Verdict::Cut => "same but for the order of texts",
            Verdict::Halves => "same but for halves rounded down",
            Verdict::Rounded => "same to five digits",
            Verdict::Different => "different",
        }
    }
}

/// How many columns of a text's answer are keys: `g0`…, and the marks of a matrix's totals.
fn keys_of(text: &str) -> usize {
    let has = |c: &str| text.contains(&format!("AS {c}"));
    (0..4).filter(|i| has(&format!("g{i}"))).count() + (0..2).filter(|i| has(&format!("s{i}"))).count()
}

/// The engine holds texts that differ only by the case of ASCII letters as one value (en-US).
fn folded(mut rows: Value) -> Value {
    for cell in rows.as_array_mut().into_iter().flatten() {
        for v in cell.as_array_mut().into_iter().flatten() {
            if let Value::String(s) = v
                && s.as_bytes().get(4) != Some(&b'-')
            {
                s.make_ascii_lowercase();
            } else if let Value::Bool(b) = v {
                // the mark of a total is a truth value or a number
                *v = json!(u8::from(*b));
            }
        }
    }
    rows
}

/// The largest number of each column.
fn widest(rows: &Value) -> Vec<f64> {
    let mut all: Vec<f64> = Vec::new();
    for row in rows.as_array().into_iter().flatten() {
        for (i, v) in row.as_array().into_iter().flatten().enumerate() {
            if all.len() <= i {
                all.push(0.0);
            }
            if let (Some(w), Some(x)) = (all.get_mut(i), v.as_f64()) {
                *w = w.max(x.abs());
            }
        }
    }
    all
}

fn cells_agree(a: &Value, b: &Value, near: f64) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() <= near,
        _ => a == b,
    }
}

fn compared(own: &Value, other: &Value) -> Verdict {
    match within(own, other, NEAR) {
        Verdict::Different if within(own, other, ROUNDED) != Verdict::Different => Verdict::Rounded,
        v => v,
    }
}

/// Enough rows that agree for the others to be halves.
fn most(exact: usize, of: usize) -> bool {
    exact.saturating_mul(4) >= of.saturating_mul(3)
}

/// Whether every row agrees to the last of four decimals, and most of them wholly.
fn halves(own: &Value, other: &Value) -> bool {
    let near: Vec<f64> = widest(own).into_iter().map(|w| w * NEAR).collect();
    let (Some(a), Some(b)) = (own.as_array(), other.as_array()) else {
        return false;
    };
    let agree = |least: f64| {
        let row = |(a, b): &(&Value, &Value)| {
            let cells = a
                .as_array()
                .into_iter()
                .flatten()
                .zip(b.as_array().into_iter().flatten());
            cells
                .zip(&near)
                .all(|((a, b), n)| cells_agree(a, b, n.max(least)))
        };
        a.iter().zip(b).filter(row).count()
    };
    a.len() == b.len() && agree(HALF) == a.len() && most(agree(0.0), a.len())
}

fn within(own: &Value, other: &Value, near: f64) -> Verdict {
    let near: Vec<f64> = widest(own).into_iter().map(|w| w * near).collect();
    let none = Vec::new();
    let of = |v: &Value| -> Vec<Vec<Value>> {
        let rows = v.as_array().unwrap_or(&none).iter();
        rows.map(|r| r.as_array().cloned().unwrap_or_default()).collect()
    };
    let agree = |a: &[Vec<Value>], b: &[Vec<Value>]| {
        let row = |(a, b): (&Vec<Value>, &Vec<Value>)| {
            let cells = a.iter().zip(b).zip(near.iter().chain(std::iter::repeat(&0.0)));
            a.len() == b.len() && cells.into_iter().all(|((a, b), n)| cells_agree(a, b, *n))
        };
        a.len() == b.len() && a.iter().zip(b).all(row)
    };
    let (mut a, mut b) = (of(own), of(other));
    if agree(&a, &b) {
        return Verdict::Same;
    }
    // by their texts and whole numbers first: a sum's last digits decide nothing
    let key = |row: &Vec<Value>| {
        let of = |v: &Value| match v.as_f64() {
            Some(x) if x.fract() != 0.0 || x.abs() > 1e15 => String::new(),
            _ => v.to_string().trim_end_matches(".0").to_string(),
        };
        row.iter().map(of).collect::<Vec<String>>()
    };
    a.sort_by_cached_key(key);
    b.sort_by_cached_key(key);
    if agree(&a, &b) {
        Verdict::Ties
    } else {
        Verdict::Different
    }
}

/// Whether a table in the order of its first value shows the same values in both answers.
fn same_values(q: &Question, own: &Value, other: &Value) -> bool {
    let Some(text) = q.asked() else {
        return false;
    };
    let ordered = text.rsplit(" ORDER BY ").next().is_some_and(|o| o.contains("a0"));
    if !ordered {
        return true;
    }
    let at = keys_of(text);
    let values = |rows: &Value| -> Vec<f64> {
        let rows = rows.as_array().into_iter().flatten();
        let mut all: Vec<f64> = rows.map(|r| r[at].as_f64().unwrap_or(0.0)).collect();
        all.sort_by(f64::total_cmp);
        all
    };
    let (a, b) = (values(own), values(other));
    let near = a.iter().fold(0.0, |m: f64, x| m.max(x.abs())) * NEAR;
    a.len() == b.len() && a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= near)
}

/// The first row that differs, for whoever looks for the wrong one.
fn difference(own: &Value, other: &Value) -> Value {
    let rows = |v: &Value| v.as_array().map_or(0, Vec::len);
    let near: Vec<f64> = widest(own).into_iter().map(|w| w * NEAR).collect();
    let at = (0..rows(own).max(rows(other))).find(|i| {
        let cells = |v: &Value| v[*i].as_array().cloned().unwrap_or_default();
        let (a, b) = (cells(own), cells(other));
        let far = |((a, b), n): ((&Value, &Value), &f64)| !cells_agree(a, b, *n);
        a.len() != b.len() || a.iter().zip(&b).zip(&near).any(far)
    });
    let at = at.unwrap_or(0);
    json!({"rows": [rows(own), rows(other)], "at": at, BICRAFT: own[at], "other": other[at]})
}

// ---------------------------------------------------------------------------------------------
// The report
// ---------------------------------------------------------------------------------------------

/// The questions an import can prepare: totals of whole columns, from the statistics of their segments,
/// and how many values a column has, from its dictionary.
const PREPARED: [&str; 2] = [asks::Kind::Card.title(), asks::Kind::Distinct.title()];

/// Two times this near are level.
const LEVEL: f64 = 1.1;

/// A question's times: BIcraft's, and each rival's that counts.
struct Line {
    id: String,
    kind: String,
    own: f64,
    own_runs: String,
    rivals: BTreeMap<String, f64>,
    /// The shortest and longest runs of a rival, or why it has no time that counts.
    without: BTreeMap<String, String>,
    /// BIcraft read no row: its answer was prepared with the column ([`PREPARED`]).
    kept: bool,
    way: String,
}

impl Line {
    fn of(q: &Value) -> Option<Line> {
        // stopped, or refused: a loss, whoever's it is
        let time = |v: &Value| {
            let failed = v.get("over_s").is_some() || v.get("error").is_some();
            if failed {
                Some(f64::INFINITY)
            } else {
                v["median_s"].as_f64()
            }
        };
        let own = &q["systems"][BICRAFT];
        let (mut rivals, mut without) = (BTreeMap::new(), BTreeMap::new());
        for d in Dialect::ALL {
            let v = &q["systems"][d.name()];
            if v.is_null() {
                // not asked in this run (`--rivals`)
                continue;
            }
            let e = v["error"].as_str().unwrap_or("");
            let why = if v["answer"].as_str() == Some("different") {
                "different answer".to_string()
            } else if e.starts_with("no text") {
                e.chars().take(90).collect()
            } else if let Some(t) = time(v) {
                rivals.insert(d.name().to_string(), t);
                if t.is_finite() {
                    let _ = without.insert(d.name().to_string(), range(v));
                }
                continue;
            } else {
                "no time".to_string()
            };
            without.insert(d.name().to_string(), why);
        }
        let path = &q["path"];
        let ms = |k: &str| path[k].as_f64().unwrap_or(0.0);
        let mut way = str_of(path, "requests").to_string();
        if !str_of(path, "declined").is_empty() {
            let _ = write!(way, "; declined {}", str_of(path, "declined"));
        }
        let share = 100.0 * ms("evaluation_ms") / ms("total_ms").max(0.001);
        let read = q["rows_read"].as_f64().unwrap_or(1.0).max(1.0);
        let _ = write!(
            way,
            "; {share:.0} % outside the store; {:.1} × the rows",
            ms("rows_scanned") / read
        );
        Some(Line {
            id: str_of(q, "id").into(),
            kind: str_of(q, "kind").into(),
            own: time(own)?,
            own_runs: range(own),
            rivals,
            without,
            kept: PREPARED.contains(&str_of(q, "kind")) && path["rows_scanned"].as_f64() == Some(0.0),
            way,
        })
    }

    fn fastest(&self) -> Option<(&str, f64)> {
        let all = self.rivals.iter().map(|(n, t)| (n.as_str(), *t));
        all.min_by(|a, b| a.1.total_cmp(&b.1))
    }

    /// BIcraft's time over the fastest rival's: above one, it loses.
    fn factor(&self) -> Option<f64> {
        let f = self.fastest().map(|(_, t)| self.own / t.max(1e-9))?;
        (!f.is_nan()).then_some(f)
    }
}

/// The shortest and the longest run.
fn range(v: &Value) -> String {
    let runs = seconds(&v["runs_s"]);
    let (low, high) = runs
        .iter()
        .fold((f64::MAX, 0.0f64), |(l, h), t| (l.min(*t), h.max(*t)));
    if runs.is_empty() {
        String::new()
    } else {
        format!(" ({}–{})", time_text(low), time_text(high))
    }
}

fn time_text(s: f64) -> String {
    if s.is_infinite() {
        "stopped or refused".into()
    } else if s < 0.01 {
        format!("{:.2} ms", s * 1e3)
    } else if s < 1.0 {
        format!("{:.1} ms", s * 1e3)
    } else {
        format!("{s:.2} s")
    }
}

/// `×2.0 faster than …`, as the other tables say it.
fn beside(l: &Line) -> String {
    let Some((name, _)) = l.fastest() else {
        return "nobody else answered".into();
    };
    let f = l.factor().unwrap_or(1.0);
    if !f.is_finite() || f == 0.0 {
        return if f == 0.0 {
            "the only one to answer".into()
        } else {
            "stopped or refused".into()
        };
    }
    if f <= 1.0 {
        format!("×{:.1} faster than {}", 1.0 / f, label(name))
    } else {
        format!("×{f:.1} slower than {}", label(name))
    }
}

/// How BIcraft stands over some questions.
fn standing(md: &mut String, what: &str, lines: &[&Line]) {
    let compared: Vec<(f64, &&Line)> = lines.iter().filter_map(|l| Some((l.factor()?, l))).collect();
    let n = |of: &dyn Fn(f64) -> bool| compared.iter().filter(|(f, _)| of(*f)).count();
    // (the usual mean of ratios: twice as fast and twice as slow are level)
    let logs: Vec<f64> = compared
        .iter()
        .map(|(f, _)| f.ln())
        .filter(|l| l.is_finite())
        .collect();
    let mean = (logs.iter().sum::<f64>() / logs.len().max(1) as f64).exp();
    let factors: Vec<f64> = compared.iter().map(|(f, _)| *f).collect();
    let mut against = String::new();
    for d in Dialect::ALL {
        let of = |l: &&&Line| l.rivals.get(d.name()).map(|t| l.own / t.max(1e-9));
        let all: Vec<f64> = lines.iter().filter_map(|l| of(&l)).collect();
        let ahead = all.iter().filter(|f| **f <= 1.0).count();
        let _ = write!(against, " {ahead} of {} |", all.len());
    }
    let _ = writeln!(
        md,
        "| {what} | {} | {} | {} | {} | {} | {:.2} | {:.2} |{against}",
        lines.len(),
        compared.len(),
        n(&|f| f <= 1.0),
        n(&|f| (1.0 / LEVEL..=LEVEL).contains(&f)),
        n(&|f| f > LEVEL),
        median(&factors).unwrap_or(f64::NAN),
        mean,
    );
}

fn listed(md: &mut String, lines: &[&Line]) {
    let names: Vec<&str> = Dialect::ALL.iter().map(|d| label(d.name())).collect();
    let _ = writeln!(
        md,
        "| Question | Asks | BIcraft | {} | BIcraft beside the fastest | Way |\n|---|---|---:|{}---|---|",
        names.join(" | "),
        "---:|".repeat(names.len())
    );
    for l in lines {
        let cell = |d: &Dialect| match (l.rivals.get(d.name()), l.without.get(d.name())) {
            (Some(t), runs) => time_text(*t) + runs.map_or("", String::as_str),
            (_, Some(why)) => why.replace('|', "/"),
            _ => "–".into(),
        };
        let cells: Vec<String> = Dialect::ALL.iter().map(cell).collect();
        let _ = writeln!(
            md,
            "| {} | {} | {}{} | {} | {} | {} |",
            l.id,
            l.kind,
            time_text(l.own),
            l.own_runs,
            cells.join(" | "),
            beside(l),
            l.way
        );
    }
    md.push('\n');
}

/// What each system paid before its first answer.
fn costs(md: &mut String, models: &[Value]) {
    let names: Vec<&str> = std::iter::once(BICRAFT)
        .chain(Dialect::ALL.iter().map(|d| d.name()))
        .collect();
    let heads: Vec<&str> = names.iter().map(|n| label(n)).collect();
    let _ = writeln!(
        md,
        "\nWhat it costs: seconds from CSV files to BIcraft's compressed file, from typed Parquet files to \
         the others' memory; the peak memory of each process over the whole model:\n\n\
         | Model | BIcraft's import | File | {} | Peak: {} |\n|---|{}",
        heads
            .iter()
            .skip(1)
            .map(|n| format!("{n}, load"))
            .collect::<Vec<_>>()
            .join(" | "),
        heads.join(" | "),
        "---:|".repeat(2 + 2 * names.len() - 1)
    );
    for m in models {
        let load = |n: &&str| m["load_s"][*n].as_f64().map_or("–".into(), time_text);
        let peak = |n: &&str| {
            m["peak_mb"][*n]
                .as_f64()
                .map_or("–".into(), |p| format!("{p:.0} MB"))
        };
        let _ = writeln!(
            md,
            "| {} | {} | {:.0} MB | {} | {} |",
            str_of(m, "kind"),
            m["build_s"].as_f64().map_or("–".into(), time_text),
            m["bytes"].as_f64().unwrap_or(0.0) / f64::from(1u32 << 20),
            names.iter().skip(1).map(load).collect::<Vec<_>>().join(" | "),
            names.iter().map(peak).collect::<Vec<_>>().join(" | ")
        );
    }
    md.push('\n');
}

/// The tables of one size and seed.
fn report_of(title: &str, models: &[Value]) -> String {
    let queries = models
        .iter()
        .flat_map(|m| m["queries"].as_array().into_iter().flatten());
    let queries: Vec<&Value> = queries.collect();
    let mut all: Vec<Line> = queries.iter().filter_map(|q| Line::of(q)).collect();
    all.sort_by(|a, b| b.own.total_cmp(&a.own));
    let mut md = format!("### {title}\n\n");
    let names: Vec<String> = Dialect::ALL
        .iter()
        .map(|d| format!("Ahead of {}", label(d.name())))
        .collect();
    let _ = writeln!(
        md,
        "| Questions | Asked | Compared | First | Level (within 10 %) | Behind | Median factor | Mean factor | {} |\n\
         |---|{}",
        names.join(" | "),
        "---:|".repeat(7 + names.len())
    );
    // an answer made when the data was imported is not compared
    let every: Vec<&Line> = all.iter().filter(|l| !l.kept).collect();
    let tenth = every.len().div_ceil(10);
    standing(&mut md, "All that read rows", &every);
    standing(
        &mut md,
        "BIcraft's slowest tenth",
        every.get(..tenth).unwrap_or(&every),
    );
    for d in Dialect::ALL {
        let mut its: Vec<&Line> = every
            .iter()
            .copied()
            .filter(|l| l.rivals.contains_key(d.name()))
            .collect();
        let time = |l: &Line| l.rivals.get(d.name()).copied().unwrap_or(0.0);
        its.sort_by(|a, b| time(b).total_cmp(&time(a)));
        standing(
            &mut md,
            &format!("{}'s slowest tenth", label(d.name())),
            its.get(..tenth).unwrap_or(&its),
        );
    }
    let kept: Vec<&str> = all.iter().filter(|l| l.kept).map(|l| l.id.as_str()).collect();
    if !kept.is_empty() {
        let _ = writeln!(
            md,
            "\nLeft out, answered by BIcraft without reading a row, from what the import prepared: {}.",
            kept.join(", ")
        );
    }
    let _ = writeln!(
        md,
        "\nA factor is BIcraft's time over the fastest rival's: below one, BIcraft is ahead.\n\n\
         The twenty where BIcraft is slowest:\n"
    );
    listed(&mut md, every.get(..20).unwrap_or(&every));
    let mut lost: Vec<&Line> = every
        .iter()
        .copied()
        .filter(|l| l.factor().is_some_and(|f| f > LEVEL))
        .collect();
    let behind = |l: &Line| l.own - l.fastest().map_or(l.own, |(_, t)| t);
    lost.sort_by(|a, b| behind(b).total_cmp(&behind(a)));
    let _ = writeln!(md, "Every loss of more than 10 %, the most time lost first:\n");
    listed(&mut md, &lost);

    let _ = writeln!(
        md,
        "By kind of question:\n\n| Asks | Compared | First | Median factor | Worst |\n|---|---:|---:|---:|---:|"
    );
    let mut kinds: BTreeMap<&str, Vec<f64>> = BTreeMap::new();
    for l in &all {
        kinds.entry(&l.kind).or_default().extend(l.factor());
    }
    for (kind, f) in kinds {
        let first = f.iter().filter(|f| **f <= 1.0).count();
        let worst = f.iter().copied().fold(0.0, f64::max);
        let _ = writeln!(
            md,
            "| {kind} | {} | {first} | {:.2} | {worst:.2} |",
            f.len(),
            median(&f).unwrap_or(f64::NAN)
        );
    }
    costs(&mut md, models);
    let mut answers: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut notes = String::new();
    for m in models {
        if let Some(e) = m["error"].as_str() {
            let first: String = e
                .lines()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(300)
                .collect();
            let _ = writeln!(
                notes,
                "- **{}: BIcraft could not make the model; its {} questions are lost to it**: {first}",
                str_of(m, "kind"),
                m["asked"]
            );
        }
    }
    for q in &queries {
        if let Some(e) = q["systems"][BICRAFT]["error"].as_str() {
            let _ = writeln!(notes, "- {}: BIcraft: {e}", str_of(q, "id"));
        }
        for d in Dialect::ALL {
            let v = &q["systems"][d.name()];
            let word = match (v["answer"].as_str(), v["error"].as_str()) {
                (_, Some(_)) => "no answer",
                (Some(w), _) => w,
                _ => "not compared",
            };
            *answers
                .entry((label(d.name()).to_string(), word.to_string()))
                .or_default() += 1;
            let said = match (v["error"].as_str(), v.get("over_s"), v.get("differs")) {
                (Some(e), ..) => e.to_string(),
                (_, Some(_), _) => "stopped at the time allowed".into(),
                (.., Some(d)) => format!("another answer: {d}"),
                _ => continue,
            };
            let _ = writeln!(
                notes,
                "- {} ({}): {}: {said}",
                str_of(q, "id"),
                str_of(q, "kind"),
                label(d.name())
            );
        }
    }
    let _ = writeln!(md, "\nThe answers beside BIcraft's:\n");
    for ((name, word), n) in answers {
        let _ = writeln!(md, "- {name}: {word}: {n}");
    }
    let spread = |q: &&Value| {
        let runs = seconds(&q["systems"][BICRAFT]["runs_s"]);
        let (low, high) = runs
            .iter()
            .fold((f64::MAX, 0.0f64), |(l, h), t| (l.min(*t), h.max(*t)));
        median(&runs).map(|m| (high - low) / m)
    };
    let spreads: Vec<f64> = queries.iter().filter_map(spread).collect();
    let _ = writeln!(
        md,
        "\nSpread of BIcraft's runs, (longest − shortest) / median: {:.0} % for the median question.\n",
        100.0 * median(&spreads).unwrap_or(f64::NAN)
    );
    if !notes.is_empty() {
        let _ = writeln!(
            md,
            "Answers that are not the same to the ninth digit, and questions without one (counted unless said \"different\" above):\n\n{notes}"
        );
    }
    md
}

/// The questions of dates of one size, seed and number of threads: each beside the earlier BIcraft and
/// the fastest other.
fn dates_of(title: &str, models: &[Value]) -> String {
    let mut md = format!(
        "### Dates: {title}\n\n| Question | Asks | Before | After | Before / after | Fastest other | Other / after |\n\
         |---|---|---:|---:|---:|---:|---:|\n"
    );
    let (mut gains, mut factors, mut under) = (Vec::new(), Vec::new(), 0);
    let mut notes = String::new();
    let queries = models
        .iter()
        .flat_map(|m| m["queries"].as_array().into_iter().flatten());
    for q in queries {
        let Some(l) = Line::of(q) else {
            let _ = writeln!(notes, "- {}: BIcraft has no time", str_of(q, "id"));
            continue;
        };
        for d in Dialect::ALL {
            let v = &q["systems"][d.name()];
            if let Some(e) = v["error"].as_str() {
                let _ = writeln!(notes, "- {}: {}: {e}", l.id, label(d.name()));
            } else if let Some(said) = v.get("differs") {
                let _ = writeln!(notes, "- {}: {}: {}: {said}", l.id, label(d.name()), v["answer"]);
            }
        }
        let before = q["systems"][BASE]["median_s"].as_f64();
        let gain = before.map(|b| b / l.own.max(1e-9));
        gains.extend(gain);
        let other = l
            .fastest()
            .map(|(n, t)| (label(n).to_string(), t, t / l.own.max(1e-9)));
        if let Some((_, _, f)) = &other {
            factors.push(*f);
            under += usize::from(*f < 2.0);
        }
        let by = q["dax"]
            .as_str()
            .and_then(|d| d.split("SUMMARIZECOLUMNS(").nth(1));
        let by = by.and_then(|t| t.split(", \"a0\"").next()).unwrap_or("");
        let _ = writeln!(
            md,
            "| {} | {}, by {by} | {} | {}{} | {} | {} | {} |",
            l.id,
            l.kind,
            before.map_or("–".into(), time_text),
            time_text(l.own),
            l.own_runs,
            gain.map_or("–".into(), |g| format!("{g:.1}")),
            other
                .as_ref()
                .map_or("–".into(), |(n, t, _)| format!("{} {n}", time_text(*t))),
            other.as_ref().map_or("–".into(), |(_, _, f)| format!("{f:.2}")),
        );
    }
    let _ = writeln!(
        md,
        "\nMedian of before / after: {:.2}; of the fastest other / after: {:.2}; under 2: {under} of {}.\n\n{notes}",
        median(&gains).unwrap_or(f64::NAN),
        median(&factors).unwrap_or(f64::NAN),
        factors.len()
    );
    md
}

/// The tables of every size and seed measured in `work`; none when there is none.
pub fn report(work: &Path) -> Result<Option<String>, String> {
    let mut md: Vec<String> = Vec::new();
    for (folder, threads) in [("unseen".to_string(), None)]
        .into_iter()
        .chain((1..=256).map(|n| (format!("{DATES}{n}"), Some(n))))
    {
        md.extend(report_in(&work.join(folder), threads)?);
    }
    Ok((!md.is_empty()).then(|| md.join("\n")))
}

fn report_in(folder: &Path, threads: Option<usize>) -> Result<Option<String>, String> {
    if !folder.is_dir() {
        return Ok(None);
    }
    let list = |d: &Path| -> Result<Vec<PathBuf>, String> {
        let read = std::fs::read_dir(d).map_err(|e| format!("{}: {e}", d.display()))?;
        let mut all: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
        all.sort();
        Ok(all)
    };
    let mut parts: Vec<((u64, u64), Vec<Value>)> = Vec::new();
    for dir in list(folder)? {
        let named = dir
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.split_once('-'));
        let Some((Ok(rows), Ok(seed))) = named.map(|(r, s)| (r.parse(), s.parse())) else {
            continue;
        };
        let models: Result<Vec<Value>, String> = list(&dir)?.iter().map(|f| read_json(f)).collect();
        parts.push(((rows, seed), models?));
    }
    parts.sort_by_key(|(order, _)| *order);
    let md = parts
        .iter()
        .filter(|(_, m)| !m.is_empty())
        .map(|((rows, seed), m)| {
            let title = format!("{rows} rows, seed {seed}, {} models", m.len());
            match threads {
                Some(n) => dates_of(&format!("{title}, threads: {n}"), m),
                None => report_of(&title, m),
            }
        });
    Ok(Some(md.collect::<Vec<_>>().join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_the_same_up_to_rounding_case_and_the_order_of_ties() {
        let own = folded(json!([["Ab", 2.0, 1_000.0], ["c", 2.0, null]]));
        let with = |rows: Value| compared(&own, &folded(rows));
        assert_eq!(
            with(json!([["AB", 2, 1_000.000_000_1], ["C", 2.0, null]])),
            Verdict::Same
        );
        assert_eq!(with(json!([["c", 2, null], ["ab", 2.0, 1_000.0]])), Verdict::Ties);
        assert_eq!(
            with(json!([["ab", 2, 1_000.1], ["c", 2.0, null]])),
            Verdict::Different
        );
        // a blank is no zero, and a missing row is no row
        assert_eq!(
            with(json!([["ab", 2, 1_000.0], ["c", 2.0, 0]])),
            Verdict::Different
        );
        assert_eq!(with(json!([["ab", 2, 1_000.0]])), Verdict::Different);
        assert_eq!(
            with(json!([["ab", 2, 1_000.001], ["c", 2.0, null]])),
            Verdict::Rounded
        );
    }

    #[test]
    fn a_half_on_a_few_rows_is_a_rounding_and_on_many_an_error() {
        let rows = |low: usize| {
            let row = |i: usize| json!([i, if i < low { 0.1812 } else { 0.1813 }]);
            Value::Array((0..12).map(row).collect())
        };
        assert!(halves(&rows(0), &rows(2)));
        assert!(!halves(&rows(0), &rows(9)));
    }

    fn question(id: &str, own: f64, others: [Value; 3]) -> Value {
        let mut systems = json!({"bicraft": {"median_s": own, "runs_s": [own]}});
        for (d, v) in Dialect::ALL.iter().zip(others) {
            systems[d.name()] = v;
        }
        json!({"id": id, "kind": "rank", "rows_read": 10, "systems": systems, "path": {"rows_scanned": 10}})
    }

    #[test]
    fn only_a_time_beside_the_same_answer_counts() {
        let same = |t: f64| json!({"median_s": t, "answer": "same", "runs_s": [t]});
        let wrong =
            json!({"median_s": 0.001, "answer": "different", "differs": {"at": 3}, "runs_s": [0.001]});
        let failed = json!({"error": "not implemented"});
        let q = question("wide 01", 2.0, [same(4.0), wrong, failed]);
        let l = Line::of(&q).unwrap();
        assert_eq!(l.fastest(), Some(("duckdb", 4.0)));
        assert_eq!(l.factor(), Some(0.5));
        // refused by BIcraft: a loss, not a line left out
        let mut refused = q.clone();
        refused["systems"][BICRAFT] = json!({"error": "refused"});
        assert_eq!(Line::of(&refused).unwrap().factor(), Some(f64::INFINITY));
        // the other two are said, not dropped
        let md = report_of("t", &[json!({"queries": [q]})]);
        assert!(
            md.contains("not implemented") && md.contains("another answer"),
            "{md}"
        );
    }

    #[test]
    fn the_most_time_lost_comes_first() {
        let same = |t: f64| json!({"median_s": t, "answer": "same", "runs_s": [t]});
        let q = |id: &str, own: f64, t: f64| question(id, own, [same(t), same(9.0), same(9.0)]);
        let md = report_of(
            "t",
            &[json!({"queries": [q("a", 0.5, 0.01), q("b", 3.0, 2.0), q("c", 1.0, 5.0)]})],
        );
        let (_, lost) = md.split_once("Every loss").unwrap();
        let (lost, _) = lost.split_once("By kind").unwrap();
        assert!(
            lost.find("| b |").unwrap() < lost.find("| a |").unwrap(),
            "{lost}"
        );
        assert!(!lost.contains("| c |"), "{lost}");
    }
}
