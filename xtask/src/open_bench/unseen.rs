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

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{BASE, BICRAFT, SPREAD, composed, label, mb, rows_of, seconds, spread};
use crate::engine_bench::{Mcp, eval_params, median, read_json, str_of, write};
use crate::engine_unseen::sql::{self, Dialect};
use crate::engine_unseen::{asks, build, models, path_of};

/// What to measure, and with what.
#[derive(Clone)]
pub struct Plan {
    pub bin: PathBuf,
    pub python: PathBuf,
    pub scripts: PathBuf,
    pub work: PathBuf,
    pub seed: u64,
    pub runs: usize,
    pub threads: usize,
    /// The numbers of threads to ask with, each with the processors the engines see; none: `threads` alone.
    pub cores: Vec<(usize, usize)>,
    /// The processors each engine is kept on, when this process is not kept there itself.
    pub seen: Option<usize>,
    pub only: Vec<String>,
    /// The engines BIcraft takes turns with; DuckDB is always one (it settles cut answers).
    pub rivals: Vec<Dialect>,
    pub timeout: Duration,
    pub keep: bool,
    /// The questions of dates ([`asks::dated`]) in the place of the others.
    pub dates: bool,
    /// The lists of rows alone.
    pub lists: bool,
    /// An earlier `bicraft-cli`, timed beside.
    pub base: Option<PathBuf>,
    /// Bytes past which a process starts again before the next question.
    pub memory: u64,
    /// The script that holds the rivals' data, and what the processes of the engines have in their environment.
    pub helper: &'static str,
    pub env: Vec<(String, String)>,
}

/// The folder of the results of the questions of dates, before the number of threads.
const DATES: &str = "dates-t";

/// Columns loaded and rows warmed up for the first run of a rival.
const FIRST: Duration = Duration::from_secs(1_800);

/// Times the fastest text's trial within which another text is timed too.
const CLOSE: f64 = 1.3;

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
    /// A program that sees the processors of `seen` alone, the last ones.
    fn kept(&self, program: &Path) -> Command {
        let Some(seen) = self.seen else {
            return Command::new(program);
        };
        let all = super::threads();
        let mut c = Command::new("taskset");
        c.arg("-c")
            .arg(format!("{}-{}", all.saturating_sub(seen), all.saturating_sub(1)))
            .arg(program);
        c
    }

    /// The folder of the results of a size.
    fn results(&self, rows: u64, cores: Option<(usize, usize)>) -> PathBuf {
        let part = match cores {
            Some((n, seen)) if n == seen => format!("cores-t{n}"),
            Some((n, seen)) => format!("cores-t{n}-seen{seen}"),
            None if self.lists => format!("lists-t{}", self.threads),
            None if self.dates => format!("{DATES}{}", self.threads),
            None => "unseen".into(),
        };
        self.work.join(part).join(format!("{rows}-{}", self.seed))
    }

    fn model(&self, kind: &str, rows: u64) -> Option<models::Model> {
        let m = models::model(kind, self.seed, rows)?;
        Some(if self.dates { models::with_weeks(m) } else { m })
    }

    fn questions(&self, m: &models::Model) -> Vec<Question> {
        let mut all = questions(m, self.seed, self.dates);
        all.retain(|q| !self.lists || LISTS.contains(&q.kind.as_str()));
        all
    }

    pub fn run(&self, rows: u64) -> Result<(), String> {
        let mut turns: Vec<Option<(usize, usize)>> = self.cores.iter().copied().map(Some).collect();
        if turns.is_empty() {
            turns.push(None);
        }
        for cores in &turns {
            let out = self.results(rows, *cores);
            std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        }
        for kind in models::KINDS {
            // who goes first changes from a model to the next
            turns.rotate_left(1);
            let file = |cores| self.results(rows, cores).join(format!("{kind}.json"));
            let wanted = self.only.is_empty() || self.only.iter().any(|k| k == kind);
            let left: Vec<_> = turns.iter().filter(|c| !file(**c).is_file()).copied().collect();
            if !wanted || left.is_empty() {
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
                    for cores in &left {
                        write(&file(*cores), &none.to_string())?;
                    }
                    std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                    continue;
                }
            };
            let made = start.elapsed().as_secs_f64();
            for cores in left {
                let mut plan = self.clone();
                if let Some((threads, seen)) = cores {
                    (plan.threads, plan.seen) = (threads, Some(seen));
                }
                let mut measured = plan.measure(&m, &dir)?;
                measured["rows"] = json!(rows);
                measured["build_s"] = json!(build_s);
                measured["machine"] = super::machine();
                measured["version"] = json!(super::command_text(&self.bin, &["--version"]));
                let text = serde_json::to_string_pretty(&measured).map_err(|e| e.to_string())?;
                write(&file(cores), &text)?;
            }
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
        columns_read(dir, &asked, &BTreeSet::new())?;

        let mut systems = vec![System::own(self, dir, BICRAFT, Form::File)?];
        for d in &self.rivals {
            systems.push(System::rival(self, dir, *d, Form::Memory)?);
        }
        if self.base.is_some() {
            systems.push(System::own(self, dir, BASE, Form::File)?);
        }
        let mut all = Vec::new();
        let mut peaks: BTreeMap<&str, f64> = BTreeMap::new();
        for (i, q) in asked.iter().enumerate() {
            let mut one = json!({
                "id": q.id, "kind": q.kind, "dax": q.dax,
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
            // (a question that ended the process once would end it again)
            let lost = one["systems"][BICRAFT].get("error").is_some();
            if let Some(System::Own { mcp, .. }) = systems.first_mut().filter(|_| !lost) {
                one["path"] = trace(mcp, q, self.timeout)?.unwrap_or_default();
            }
            all.push(one);
        }
        let loads: BTreeMap<&str, Option<f64>> = systems.iter().map(|s| (s.name(), s.load_s())).collect();
        let took: BTreeMap<&str, Value> = systems.iter().map(|s| (s.name(), s.took())).collect();
        for s in &systems {
            let peak = peaks.entry(s.name()).or_default();
            *peak = peak.max(s.peak_mb().unwrap_or(0.0));
        }
        systems.into_iter().for_each(System::close);
        Ok(json!({
            "kind": m.kind, "traits": m.traits, "seed": self.seed, "queries": all, "peak_mb": peaks, "load_s": loads,
            "threads": self.threads, "seen": self.seen, "took": took,
            "bytes": std::fs::metadata(dir.join("bench.pbix")).map_or(0, |f| f.len()),
        }))
    }

    /// One question: runs of each system that do not count, the answers compared, then the rounds.
    ///
    /// Each text of a rival runs twice first, and each answer is compared. The rounds time every text about
    /// as fast as its fastest right one ([`CLOSE`]), and the least median counts: one lucky run
    /// chooses nothing. The fastest of those that join before they group is timed too, whatever it takes, and
    /// kept apart (`joined`): what the bench said before it had the others.
    fn question(&self, q: &Question, turn: usize, systems: &mut [System]) -> Result<Value, String> {
        let mut out = json!({});
        // the texts to time for each system
        let mut chosen: Vec<Vec<usize>> = Vec::new();
        let mut own: Option<Value> = None;
        for i in 0..systems.len() {
            let Some(s) = systems.get_mut(i) else {
                continue;
            };
            let (name, joined) = (s.name(), q.joined(s));
            let mut tried: Vec<Tried> = Vec::new();
            for form in 0..q.forms(s) {
                let first = s.ask(self, q, form, true)?;
                let failed = first.get("error").or(first.get("over_s")).is_some();
                let second = if failed {
                    first.clone()
                } else {
                    s.ask(self, q, form, false)?
                };
                let seconds = second["s"].as_f64().unwrap_or(f64::INFINITY);
                tried.push(Tried {
                    form,
                    seconds,
                    first,
                    peak_mb: None,
                    verdict: None,
                });
            }
            if i == 0 {
                own = tried.first().and_then(|t| t.first.get("rows").cloned());
            } else if let Some(own) = &own {
                for t in &mut tried {
                    if let Some(rows) = t.first.get("rows") {
                        t.verdict = Some(self.verdict(q, own, rows, systems.get_mut(1))?);
                    }
                }
            }
            let mut forms = best_forms(q, name, tried.iter_mut().collect(), own.as_ref(), &mut out)?;
            let before = tried.iter().filter(|t| t.form < joined && t.right());
            let before = before.min_by(|a, b| a.seconds.total_cmp(&b.seconds));
            forms.extend(before.map(|t| t.form).filter(|f| !forms.contains(f)));
            chosen.push(forms);
        }
        self.rounds(q, turn, systems, &chosen, &mut out, (self.runs, self.runs))?;
        Ok(out)
    }

    /// The runs that count, each system in its turn with each of its `chosen` texts: the least median of
    /// a system is its time. The first of `rounds` is how many every question has; more, up to the second, when
    /// they do not settle it ([`settles`]), and every system runs again.
    pub(super) fn rounds(
        &self,
        q: &Question,
        turn: usize,
        systems: &mut [System],
        chosen: &[Vec<usize>],
        out: &mut Value,
        rounds: (usize, usize),
    ) -> Result<(), String> {
        let mut runs: Vec<BTreeMap<usize, Vec<f64>>> = systems.iter().map(|_| BTreeMap::new()).collect();
        let mut used = runs.clone();
        for round in 0..rounds.1 {
            if round >= rounds.0 && settles(&runs) {
                break;
            }
            for step in 0..systems.len() {
                let i = (turn + round + step) % systems.len();
                let (Some(s), Some(times)) = (systems.get_mut(i), runs.get_mut(i)) else {
                    continue;
                };
                let name = s.name();
                for form in chosen.get(i).into_iter().flatten() {
                    if out[name].get("error").is_some() || out[name].get("over_s").is_some() {
                        break;
                    }
                    let before = s.busy();
                    let r = s.ask(self, q, *form, false)?;
                    if let Some(u) = used.get_mut(i) {
                        u.entry(*form).or_default().push((s.busy() - before).max(0.0));
                    }
                    for k in ["error", "over_s"] {
                        if let Some(v) = r.get(k) {
                            out[name][k] = v.clone();
                        }
                    }
                    times.entry(*form).or_default().extend(r["s"].as_f64());
                }
            }
        }
        for ((s, times), used) in systems.iter().zip(runs).zip(used) {
            let least = |under: usize| {
                let all = times.iter().filter(|(f, _)| **f < under);
                let all = all.filter_map(|(f, t)| Some((*f, median(t)?, t)));
                all.min_by(|a, b| a.1.total_cmp(&b.1))
            };
            let best = least(usize::MAX);
            let name = s.name();
            out[name]["busy_s"] = json!(best.and_then(|b| used.get(&b.0)).and_then(|u| median(u)));
            out[name]["median_s"] = json!(best.map(|b| b.1));
            out[name]["runs_s"] = json!(best.map(|b| b.2));
            if let System::Rival { of, .. } = s
                && let Some(Ok(texts)) = q.sql.get(of)
            {
                let form = best.map_or(0, |b| b.0);
                out[name]["sql"] = json!(texts.all.get(form));
                out[name]["early"] = json!(form >= texts.joined);
                out[name]["joined"] = json!(least(texts.joined).map(|b| b.1));
                out[name]["form"] = json!(form);
            }
        }
        Ok(())
    }

    /// A rival's answer beside BIcraft's; `duck` settles two answers cut at other rows.
    pub(super) fn verdict(
        &self,
        q: &Question,
        own: &Value,
        rows: &Value,
        duck: Option<&mut System>,
    ) -> Result<Verdict, String> {
        let limit = q.shown();
        let truncated = |rows: &Value| rows.as_array().is_some_and(|r| r.len() >= limit);
        let verdict = judged(q, own, rows);
        let fixed = q.rounded();
        if verdict == Verdict::Different && truncated(own) && truncated(rows) {
            // two orders of the same texts may cut the answer at other rows: each of them has to
            // be a row of the whole one
            if let Some(d) = duck
                && d.all_rows_of(self, q, own, fixed)?
                && d.all_rows_of(self, q, rows, fixed)?
                && same_values(q, own, rows, fixed)
            {
                return Ok(Verdict::Cut);
            }
        }
        Ok(verdict)
    }
}

/// What two answers are to one another, before the rows of one cut elsewhere are looked for.
fn judged(q: &Question, own: &Value, rows: &Value) -> Verdict {
    match compared(own, rows) {
        // (no function of a composed question is worked out to a few digits alone, but a percentile: such a difference is one)
        Verdict::Rounded if !composed::numbered(&q.id) || q.between() => Verdict::Rounded,
        Verdict::Different | Verdict::Rounded if q.rounded() && halves(own, rows) => Verdict::Halves,
        Verdict::Rounded => Verdict::Different,
        v => v,
    }
}

/// Times one another within which the two fastest systems are asked again.
pub(super) const NEAR_FIRST: f64 = 1.5;

/// Whether the runs of a question say who is first and by how much: the two fastest systems are far from one
/// another, and the runs of the text that counts are alike for each system.
fn settles(runs: &[BTreeMap<usize, Vec<f64>>]) -> bool {
    let counts = runs.iter().filter_map(|texts| {
        let all = texts.values().filter_map(|t| Some((median(t)?, t)));
        all.min_by(|a, b| a.0.total_cmp(&b.0))
    });
    let mut counts: Vec<(f64, &Vec<f64>)> = counts.collect();
    counts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let near = matches!(counts.as_slice(), [first, second, ..] if second.0 < NEAR_FIRST * first.0);
    let wide = |(_, t): &(f64, &Vec<f64>)| spread(&json!({"runs_s": t})).is_some_and(|s| s > SPREAD);
    !near && !counts.iter().any(wide)
}

/// A text a system tried.
pub(super) struct Tried {
    pub form: usize,
    /// Of its second run; without end when it gave no answer.
    pub seconds: f64,
    /// What its first run gave.
    pub first: Value,
    /// The most memory its process held meanwhile, when that was looked at.
    pub peak_mb: Option<f64>,
    pub verdict: Option<Verdict>,
}

impl Tried {
    /// It gave an answer, and none that differs from BIcraft's.
    pub fn right(&self) -> bool {
        self.seconds.is_finite() && self.verdict.is_none_or(|v| v != Verdict::Different)
    }
}

/// The texts of a system worth timing: those about as fast as its fastest right one ([`CLOSE`]), the
/// fastest first. What it refused, and what its answer is worth, goes into `out`.
pub(super) fn best_forms(
    q: &Question,
    name: &str,
    mut tried: Vec<&mut Tried>,
    own: Option<&Value>,
    out: &mut Value,
) -> Result<Vec<usize>, String> {
    out[name]["tried_s"] = tried.iter().map(|t| json!(t.seconds)).collect();
    out[name]["first_s"] = tried.iter().map(|t| t.first["s"].clone()).collect();
    tried.sort_by(|a, b| a.seconds.total_cmp(&b.seconds));
    // two texts of one engine that do not agree: one of them is wrong, and it is said
    if tried.iter().any(|t| t.right()) {
        let differs = |t: &&&mut Tried| t.verdict == Some(Verdict::Different);
        let wrong: Vec<usize> = tried.iter().filter(differs).map(|t| t.form).collect();
        if !wrong.is_empty() {
            eprintln!("  {}: {name}: texts {wrong:?} give another answer", q.id);
            out[name]["wrong_texts"] = json!(wrong);
        }
        tried.retain(|t| t.verdict != Some(Verdict::Different));
    }
    let best = tried.first().ok_or("no text")?;
    for k in ["error", "over_s"] {
        if let Some(v) = best.first.get(k) {
            out[name][k] = v.clone();
        }
    }
    if let Some(verdict) = best.verdict {
        out[name]["answer"] = json!(verdict.word());
        if matches!(verdict, Verdict::Different | Verdict::Rounded | Verdict::Halves)
            && let (Some(own), Some(rows)) = (own, best.first.get("rows"))
        {
            out[name]["differs"] = difference(own, rows);
        }
    }
    let close = |t: &&&mut Tried| t.seconds.is_finite() && t.seconds <= CLOSE * best.seconds;
    Ok(tried.iter().filter(close).map(|t| t.form).collect())
}

/// The columns some question reads and those of `needed`, by their names in SQL, in `dir/columns.json`: the
/// engines load no other.
pub(super) fn columns_read(
    dir: &Path,
    asked: &[Question],
    needed: &BTreeSet<String>,
) -> Result<Vec<String>, String> {
    let texts = asked.iter().flat_map(|q| q.sql.values().flatten());
    let mut words: BTreeSet<&str> = BTreeSet::new();
    for t in texts.flat_map(|t| &t.all) {
        words.extend(t.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')));
    }
    let tables = read_json(&dir.join("tables.json"))?;
    let columns = tables.as_array().into_iter().flatten();
    let columns = columns.flat_map(|t| t["columns"].as_array().into_iter().flatten());
    let read: Vec<String> = columns
        .map(|c| str_of(c, "name"))
        .filter(|n| words.contains(n) || needed.contains(*n))
        .map(str::to_string)
        .collect();
    write(&dir.join("columns.json"), &json!(read).to_string())?;
    Ok(read)
}

/// A question in every language.
pub(super) struct Question {
    pub id: String,
    /// What it asks, in a few words.
    pub kind: String,
    pub dax: String,
    /// The texts to try for each rival, or why there is none.
    pub sql: BTreeMap<Dialect, Result<sql::Forms, String>>,
    pub rows_read: u64,
}

impl Question {
    /// DuckDB's first text, which says what the answer's columns are.
    fn asked(&self) -> Option<&str> {
        self.sql
            .get(&Dialect::DuckDb)?
            .as_ref()
            .ok()?
            .all
            .first()
            .map(String::as_str)
    }

    /// The rows its answer is cut at.
    fn shown(&self) -> usize {
        let last = self.asked().and_then(|t| t.rsplit(" LIMIT ").next());
        last.and_then(|n| n.trim().parse().ok()).unwrap_or(usize::MAX)
    }

    /// How many texts a system has to choose from.
    pub fn forms(&self, s: &System) -> usize {
        match s {
            System::Own { .. } => 1,
            System::Rival { of, .. } => self
                .sql
                .get(of)
                .map_or(1, |t| t.as_ref().map_or(1, |t| t.all.len())),
        }
    }

    /// How many of them join before they group.
    fn joined(&self, s: &System) -> usize {
        match s {
            System::Own { .. } => 1,
            System::Rival { of, .. } => match self.sql.get(of) {
                Some(Ok(t)) => t.joined,
                _ => 1,
            },
        }
    }

    /// Whether it asks for a number between two rows, which each engine works out in its own way.
    fn between(&self) -> bool {
        self.asked().is_some_and(|t| t.contains("QUANTILE_CONT("))
    }

    /// Whether its answer is rounded to the four decimals of a fixed decimal number.
    fn rounded(&self) -> bool {
        self.asked().is_some_and(|t| t.contains("ROUND("))
    }
}

pub(super) fn questions(m: &models::Model, seed: u64, dates: bool) -> Vec<Question> {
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
            kind: a.kind.title().to_string(),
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

/// Where a process has its data from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Form {
    /// The Parquet files, read into its own form, which it keeps from a question to the next.
    Memory,
    /// Its own file, opened as it is; the Parquet files, read by each question, when it has none.
    File,
    /// The Parquet files, read by each question, whether it has a file of its own or not.
    Parquet,
}

/// A process that holds the data.
pub(super) enum System {
    Own {
        name: &'static str,
        mcp: Mcp,
        dir: PathBuf,
        form: Form,
        load_s: f64,
    },
    Rival {
        of: Dialect,
        process: Rival,
        dir: PathBuf,
        form: Form,
    },
}

pub(super) struct Rival {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    peak_mb: Option<f64>,
    load_s: Option<f64>,
    /// The threads the engine says it has, and the processors it sees.
    took: Value,
}

impl Rival {
    fn start(plan: &Plan, dir: &Path, of: Dialect, form: Form) -> Result<Rival, String> {
        let mut c = plan.kept(&plan.python);
        c.envs(plan.env.iter().map(|(k, v)| (k, v)));
        c.arg(plan.scripts.join(plan.helper))
            .args(["serve", of.name()])
            .arg(dir);
        match form {
            Form::File => c.arg("again"),
            Form::Parquet => c.arg("parquet"),
            Form::Memory => &mut c,
        };
        c.env("BENCH_THREADS", plan.threads.to_string());
        // (DuckDB writes what does not fit in the memory beside where it was started, and leaves it there
        // when it is ended)
        c.current_dir(dir);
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
            took: Value::Null,
        };
        let loaded = rival.answer(FIRST)?;
        let loaded = loaded.ok_or_else(|| format!("{}: loading took too long", of.name()))?;
        rival.load_s = loaded["load_s"].as_f64();
        rival.took = loaded["took"].clone();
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
    pub fn own(plan: &Plan, dir: &Path, name: &'static str, form: Form) -> Result<System, String> {
        let (mcp, load_s) = opened(plan, dir, name, form)?;
        Ok(System::Own {
            name,
            mcp,
            dir: dir.to_path_buf(),
            form,
            load_s,
        })
    }

    pub fn rival(plan: &Plan, dir: &Path, of: Dialect, form: Form) -> Result<System, String> {
        let process = Rival::start(plan, dir, of, form)?;
        Ok(System::Rival {
            of,
            process,
            dir: dir.to_path_buf(),
            form,
        })
    }

    pub fn name(&self) -> &'static str {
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

    /// Seconds from the files to its data; BIcraft reads each column of its own file when a query first asks
    /// for it.
    pub fn load_s(&self) -> Option<f64> {
        match self {
            System::Own { load_s, form, .. } => (*form != Form::File).then_some(*load_s),
            System::Rival { process, .. } => process.load_s,
        }
    }

    pub fn pid(&self) -> u32 {
        match self {
            System::Own { mcp, .. } => mcp.pid(),
            System::Rival { process, .. } => process.child.id(),
        }
    }

    /// A file of each of its threads, of those /proc shows.
    fn of_threads(&self, file: &str) -> Vec<String> {
        let tasks = std::fs::read_dir(format!("/proc/{}/task", self.pid()));
        let tasks = tasks.into_iter().flatten().flatten();
        tasks
            .filter_map(|t| std::fs::read_to_string(t.path().join(file)).ok())
            .collect()
    }

    /// Seconds of processor its living threads have used.
    fn busy(&self) -> f64 {
        let ns = |t: &String| t.split_whitespace().next()?.parse::<f64>().ok();
        self.of_threads("schedstat").iter().filter_map(ns).sum::<f64>() / 1e9
    }

    /// Waits until it works no more by itself, so that no other engine is timed beside what it goes on with
    /// (thirty seconds at most); the seconds of processor that took.
    pub fn rested(&self) -> f64 {
        let begun = self.busy();
        let (mut last, mut still) = (begun, 0);
        for _ in 0..300 {
            std::thread::sleep(Duration::from_millis(100));
            let now = self.busy();
            still = if now - last < 0.005 { still + 1 } else { 0 };
            last = now;
            if still >= 5 {
                break;
            }
        }
        (last - begun).max(0.0)
    }

    /// The threads it has: what a rival says, the workers of BIcraft's scans and the thread that starts
    /// a scan (Linux cuts a name after 15 letters).
    pub fn took(&self) -> Value {
        match self {
            System::Rival { process, .. } => process.took.clone(),
            System::Own { .. } => {
                let names = self.of_threads("comm");
                let workers = names.iter().filter(|n| n.starts_with("bicraft-scan-0")).count();
                json!({"threads": workers.saturating_add(1), "all": names.len()})
            }
        }
    }

    /// Bytes it holds now.
    pub fn holds(&self) -> Option<u64> {
        let status = std::fs::read_to_string(format!("/proc/{}/status", self.pid())).ok()?;
        let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
        line.split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?
            .checked_mul(1024)
    }

    pub fn restart(&mut self, plan: &Plan, dir: &Path) -> Result<(), String> {
        let new = match self {
            System::Own { name, form, .. } => System::own(plan, dir, name, *form)?,
            System::Rival {
                of, process, form, ..
            } => {
                process.stop();
                System::rival(plan, dir, *of, *form)?
            }
        };
        std::mem::replace(self, new).close();
        Ok(())
    }

    pub fn close(self) {
        match self {
            System::Own { mcp, .. } => mcp.close(),
            System::Rival { mut process, .. } => process.stop(),
        }
    }

    /// One run: its seconds `s`, with its `rows` when asked; `over_s` when it was stopped, `error`.
    pub fn ask(&mut self, plan: &Plan, q: &Question, form: usize, rows: bool) -> Result<Value, String> {
        match self {
            System::Own {
                name, mcp, dir, form, ..
            } => {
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
                        *mcp = opened(plan, dir, name, *form)?.0;
                        json!({"error": format!("the engine stopped: {e}")})
                    }
                })
            }
            System::Rival {
                of,
                process,
                dir,
                form: from,
            } => {
                let text = match q.sql.get(of) {
                    Some(Ok(t)) => t.all.get(form).ok_or("no such text")?,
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
                        *process = Rival::start(plan, dir, *of, *from)?;
                        match other {
                            Ok(_) => json!({"over_s": plan.timeout.as_secs_f64()}),
                            Err(e) => json!({"error": e}),
                        }
                    }
                })
            }
        }
    }

    /// Seconds of BIcraft's answer to a question, no cache emptied first.
    pub fn ask_once(&mut self, plan: &Plan, q: &Question) -> Option<f64> {
        let System::Own { mcp, .. } = self else {
            return None;
        };
        let ms = u64::try_from(plan.timeout.as_millis()).unwrap_or(u64::MAX);
        let (s, said) = mcp.command("dax.evaluate", eval_params(&q.dax, ms)).ok()?;
        said.is_ok().then_some(s)
    }

    /// BIcraft's answer to a question and its seconds, no cache emptied first: data that are in no file yet stay loaded.
    pub fn answer_once(&mut self, plan: &Plan, q: &Question) -> Result<Value, String> {
        let System::Own { mcp, .. } = self else {
            return Err("only BIcraft is asked so".into());
        };
        let ms = u64::try_from(plan.timeout.as_millis()).unwrap_or(u64::MAX);
        let (s, said) = mcp.command("dax.evaluate", eval_params(&q.dax, ms))?;
        Ok(json!({"s": s, "rows": folded(rows_of(&said?))}))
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

/// A session with the model of `dir`, and what it took from its files. The start of the process is in
/// nobody's time.
fn opened(plan: &Plan, dir: &Path, name: &str, form: Form) -> Result<(Mcp, f64), String> {
    let earlier = plan.base.as_ref().filter(|_| name == BASE);
    let env = [
        ("BICRAFT_SCAN_THREADS", plan.threads.to_string()),
        // (a table another session kept on the disk is not a load of the files)
        ("BICRAFT_TABLE_CACHE", "off".to_string()),
    ];
    let mut program = plan.kept(earlier.unwrap_or(&plan.bin));
    program.envs(plan.env.iter().map(|(k, v)| (k, v)));
    let mut m = Mcp::start_as(program, false, &env)?;
    let t = Instant::now();
    if form == Form::File {
        let path = dir.join("bench.pbix").display().to_string();
        m.command("file.open", json!({"path": path}))?
            .1
            .map_err(|e| format!("file.open: {e}"))?;
    } else {
        let commands = read_json(&dir.join("load.json"))?;
        run_commands(&mut m, commands.as_array().map_or(&[], Vec::as_slice))?;
        let every = every_table(dir)?;
        m.command("dax.evaluate", eval_params(&every, 600_000))?
            .1
            .map_err(|e| format!("reading the tables: {e}"))?;
    }
    Ok((m, t.elapsed().as_secs_f64()))
}

pub(super) fn run_commands(m: &mut Mcp, commands: &[Value]) -> Result<(), String> {
    for c in commands {
        let id = str_of(c, "command");
        let said = m.command(id, c["params"].clone())?.1;
        said.map_err(|e| format!("{id}: {e}"))?;
    }
    Ok(())
}

/// A query that counts the rows of each table: the first one about a table never saved makes all of its columns
/// ready, their dictionaries too.
fn every_table(dir: &Path) -> Result<String, String> {
    let tables = read_json(&dir.join("tables.json"))?;
    let read = read_json(&dir.join("columns.json"))?;
    let read: BTreeSet<&str> = read
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut asked = Vec::new();
    for t in tables.as_array().into_iter().flatten() {
        let mut columns = t["columns"].as_array().into_iter().flatten();
        // (a table none of whose columns is read is not loaded)
        let Some(c) = columns.find(|c| read.contains(str_of(c, "name"))) else {
            continue;
        };
        let table = match str_of(c, "dax") {
            "" => str_of(t, "title").to_string(),
            field => field
                .rsplit_once('[')
                .map_or(field, |(table, _)| table)
                .to_string(),
        };
        asked.push(format!("\"{}\", COUNTROWS({table})", str_of(t, "name")));
    }
    Ok(format!("EVALUATE ROW({})", asked.join(", ")))
}

/// How BIcraft's engine answered, from its trace.
pub(super) fn trace(mcp: &mut Mcp, q: &Question, timeout: Duration) -> Result<Option<Value>, String> {
    mcp.command("dax.clear_cache", json!({}))?.1?;
    let mut asked = eval_params(&q.dax, u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX));
    asked["detail"] = json!(true);
    let said = mcp.command("dax.evaluate", asked)?.1.ok();
    Ok(said.as_ref().and_then(|v| v.get("detail")).map(path_of))
}

// ---------------------------------------------------------------------------------------------
// The answers
// ---------------------------------------------------------------------------------------------

/// A rival's answer beside BIcraft's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Verdict {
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
pub(super) fn folded(mut rows: Value) -> Value {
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

pub(super) fn compared(own: &Value, other: &Value) -> Verdict {
    match within(own, other, NEAR) {
        Verdict::Different if within(own, other, ROUNDED) != Verdict::Different => Verdict::Rounded,
        v => v,
    }
}

/// Enough rows that agree for the others to be halves.
fn most(exact: usize, of: usize) -> bool {
    exact.saturating_mul(4) >= of.saturating_mul(3)
}

/// The rows of an answer by their texts and whole numbers: a sum's last digits decide nothing.
fn by_keys(rows: &mut [Vec<Value>]) {
    let of = |v: &Value| match v.as_f64() {
        Some(x) if x.fract() != 0.0 || x.abs() > 1e15 => String::new(),
        _ => v.to_string().trim_end_matches(".0").to_string(),
    };
    rows.sort_by_cached_key(|row| row.iter().map(of).collect::<Vec<String>>());
}

/// Whether every row agrees to the last of four decimals, and most of them wholly, in the order of either
/// answer or by their keys (two engines may order the same texts otherwise).
fn halves(own: &Value, other: &Value) -> bool {
    let sorted = |v: &Value| {
        let rows = v.as_array().into_iter().flatten();
        let mut rows: Vec<Vec<Value>> = rows.map(|r| r.as_array().cloned().unwrap_or_default()).collect();
        by_keys(&mut rows);
        json!(rows)
    };
    halves_in_order(own, other) || halves_in_order(&sorted(own), &sorted(other))
}

fn halves_in_order(own: &Value, other: &Value) -> bool {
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
    by_keys(&mut a);
    by_keys(&mut b);
    if agree(&a, &b) {
        Verdict::Ties
    } else {
        Verdict::Different
    }
}

/// Whether a table in the order of its first value shows the same values in both answers, but for a half where
/// they are `fixed` decimals.
fn same_values(q: &Question, own: &Value, other: &Value, fixed: bool) -> bool {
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
    let near = if fixed { near.max(HALF) } else { near };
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

/// The kinds of drawn questions that list rows of the facts.
pub(super) const LISTS: [&str; 3] = [
    asks::Kind::TopRows.title(),
    asks::Kind::TopRowsOf.title(),
    asks::Kind::RowsOver.title(),
];

/// The questions an import can prepare: totals of whole columns, from the statistics of their segments,
/// and how many values a column has, from its dictionary.
const PREPARED: [&str; 2] = [asks::Kind::Card.title(), asks::Kind::Distinct.title()];

/// Two times this near are level.
pub(super) const LEVEL: f64 = 1.1;

/// A question's times: BIcraft's, and each rival's that counts.
struct Line {
    id: String,
    kind: String,
    own: f64,
    own_runs: String,
    rivals: BTreeMap<String, f64>,
    /// The same with the best text that joins before it groups.
    before: BTreeMap<String, f64>,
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
        let (mut rivals, mut before, mut without) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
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
                before.insert(d.name().to_string(), v["joined"].as_f64().unwrap_or(t));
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
            before,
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

pub(super) fn time_text(s: f64) -> String {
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

/// The seconds of all the questions that everyone answered alike, with each rival's best text and with its
/// best one that joins before it groups: what grouping first is worth to it, and what BIcraft's lead
/// owes to a bench that would not try it.
fn totals(md: &mut String, lines: &[&Line]) {
    let alike: Vec<&&Line> = lines
        .iter()
        .filter(|l| l.own.is_finite() && l.without.keys().all(|n| l.rivals.contains_key(n)))
        .filter(|l| l.rivals.values().all(|t| t.is_finite()))
        .collect();
    let _ = writeln!(
        md,
        "\nThe {} questions that every engine asked answered alike, medians added up:\n\n\
         | | Every text tried | Joined before grouped alone | Grouped first is the faster one | \
         BIcraft ahead | ×2 and more | the same two, joined first alone |\n|---|---:|---:|---:|---:|---:|---:|",
        alike.len()
    );
    let sum = |of: &dyn Fn(&Line) -> f64| time_text(alike.iter().map(|l| of(l)).sum());
    let _ = writeln!(md, "| BIcraft | {} | – | – | – | – | – |", sum(&|l| l.own));
    let least = |of: &BTreeMap<String, f64>| of.values().copied().fold(f64::INFINITY, f64::min);
    let mut line = |name: &str, now: &dyn Fn(&Line) -> f64, then: &dyn Fn(&Line) -> f64| {
        let ahead =
            |of: &dyn Fn(&Line) -> f64, times: f64| alike.iter().filter(|l| l.own * times <= of(l)).count();
        let _ = writeln!(
            md,
            "| {name} | {} | {} | {} | {} | {} | {} and {} |",
            sum(now),
            sum(then),
            alike.iter().filter(|l| now(l) < then(l)).count(),
            ahead(now, 1.0),
            ahead(now, 2.0),
            ahead(then, 1.0),
            ahead(then, 2.0),
        );
    };
    for d in Dialect::ALL {
        if alike.iter().any(|l| l.rivals.contains_key(d.name())) {
            let of = |m: &BTreeMap<String, f64>| m.get(d.name()).copied().unwrap_or(0.0);
            line(label(d.name()), &|l| of(&l.rivals), &|l| of(&l.before));
        }
    }
    line("The fastest of them", &|l| least(&l.rivals), &|l| {
        least(&l.before)
    });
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
pub(super) fn report_of(title: &str, models: &[Value]) -> String {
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
    totals(&mut md, &every);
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
        // (a composed question counts under each of its pieces)
        for kind in l.kind.split("; ") {
            kinds.entry(kind).or_default().extend(l.factor());
        }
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
    // (a set measured whole has a table of its own for that)
    if models.iter().any(|m| m.get("loading").is_none()) {
        costs(&mut md, models);
    }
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
    fn a_question_is_asked_again_while_who_is_first_is_not_sure() {
        let of = |texts: &[&[f64]]| -> BTreeMap<usize, Vec<f64>> {
            texts.iter().map(|t| t.to_vec()).enumerate().collect()
        };
        assert!(settles(&[
            of(&[&[1.0, 1.05]]),
            of(&[&[2.0, 2.0]]),
            of(&[&[2.1, 2.1]])
        ]));
        // the second is near the first; or the runs of one differ, first or not
        assert!(!settles(&[of(&[&[1.0, 1.0]]), of(&[&[1.4, 1.4]])]));
        assert!(!settles(&[of(&[&[1.0, 1.0]]), of(&[&[3.0, 4.0]])]));
        // a text that does not count may vary
        assert!(settles(&[of(&[&[1.0, 1.0]]), of(&[&[3.0, 5.0], &[2.0, 2.0]])]));
    }

    #[test]
    fn a_half_on_a_few_rows_is_a_rounding_and_on_many_an_error() {
        let rows = |low: usize| {
            let row = |i: usize| json!([i, if i < low { 0.1812 } else { 0.1813 }]);
            Value::Array((0..12).map(row).collect())
        };
        assert!(halves(&rows(0), &rows(2)));
        assert!(!halves(&rows(0), &rows(9)));
        // two engines may order the same texts otherwise
        let mut turned = rows(2);
        if let Value::Array(rows) = &mut turned {
            rows.reverse();
        }
        assert!(halves(&rows(0), &turned));
    }

    /// The sixth digit of a composed question is an error, but for a half of a fixed decimal; that of a percentile
    /// is an engine's way.
    #[test]
    fn a_composed_question_is_not_the_same_to_five_digits() {
        let asked = |id: &str, sql: &str| Question {
            id: id.into(),
            kind: String::new(),
            dax: String::new(),
            sql: BTreeMap::from([(
                Dialect::DuckDb,
                Ok(sql::Forms {
                    all: vec![format!(
                        "SELECT k AS g0, {sql} AS a0 FROM t ORDER BY a0 DESC LIMIT 4"
                    )],
                    joined: 1,
                }),
            )]),
            rows_read: 1,
        };
        let rows = |x: f64| json!([["a", 90.5], ["b", 80.25], ["c", 70.0], ["d", x]]);
        let (own, far, half) = (rows(8.187_5), rows(8.188_1), rows(8.187_4));
        let (sum, mean) = ("SUM(x)", "ROUND(AVG(x), 4)");
        assert_eq!(judged(&asked("m 07", sum), &own, &far), Verdict::Rounded);
        assert_eq!(judged(&asked("m C07", sum), &own, &far), Verdict::Different);
        assert_eq!(judged(&asked("m C07", mean), &own, &far), Verdict::Different);
        let percentile = asked("m C21", "QUANTILE_CONT(x, 0.9)");
        assert_eq!(judged(&percentile, &own, &far), Verdict::Rounded);
        assert_eq!(judged(&asked("m C07", mean), &own, &half), Verdict::Halves);
        // the values a table is ordered by, where two texts are cut at other rows
        let q = asked("m C07", mean);
        let (one, other) = (
            json!([["a", 0.5], ["b", 0.187_5]]),
            json!([["a", 0.5], ["c", 0.187_4]]),
        );
        assert!(same_values(&q, &one, &other, true) && !same_values(&q, &one, &other, false));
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

    /// What grouping first is worth to a rival: both sums are said, and who is ahead by each.
    #[test]
    fn the_totals_say_what_the_better_text_changes() {
        let same = |t: f64, joined: f64| json!({"median_s": t, "joined": joined, "answer": "same"});
        let q = question("a", 1.0, [same(0.5, 1.5), same(4.0, 4.0), same(5.0, 9.0)]);
        let lost = question(
            "b",
            1.0,
            [json!({"answer": "different"}), same(7.0, 7.0), same(7.0, 7.0)],
        );
        let md = report_of("t", &[json!({"queries": [q, lost]})]);
        assert!(
            md.contains("| DuckDB | 500.0 ms | 1.50 s | 1 | 0 | 0 | 1 and 0 |"),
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
