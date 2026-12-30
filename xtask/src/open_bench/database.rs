//! `cargo xtask open-bench database`: a set's tables loaded from a PostgreSQL server of the machine's own, by every
//! engine, to the first right answer (oracles/open-bench/METHOD.md, "Loading from a database: PostgreSQL").
//!
//! For each model: the Parquet files of the set copied into the server; every way of every engine tried once, its answers
//! compared; then the fastest way of each engine by turns, a new process each time; and what the server alone takes to write
//! the same columns to nowhere. The results stand beside the set's (`sets/<set>/database`), where [`super::grand`] finds them.
//!
//! Role: measure postgresql table (cli)

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use super::unseen::{self, Form, NEAR_FIRST, Plan, Question, System, Verdict, time_text};
use super::whole::{Piece, Whole};
use super::{BICRAFT, SPREAD, json_of, label, mb, spread};
use crate::engine_bench::{median, peak_rss, read_json, str_of, write};
use crate::engine_unseen::sql::Dialect;

/// The folder of a model's commands and lists, beside its files; that of a set's results, beside its other ones.
pub const FOLDER: &str = "database";

/// Where BIcraft puts the rows it reads from a database: in its memory, a save writing them, or in a file.
const OWN: [&str; 3] = ["memory", "pbix", "project"];

/// How a rival reads: its library, and the connections it opens.
const WAYS: [&str; 4] = ["connectorx-1", "connectorx-4", "adbc-1", "adbc-4"];

/// The loads of an engine's fastest way: at least, and at most.
const ROUNDS: (usize, usize) = (3, 5);

/// What a load refused or ended counts, in seconds.
pub const LIMIT: f64 = 300.0;

/// The first questions tried until every engine answers one alike.
const TRIED: usize = 4;

/// The connections of the server's own measure, and its runs.
const LEAST: [usize; 2] = [1, 4];

/// The server, and where the results of the ways are.
pub struct Database {
    pub whole: Whole,
    pub port: u16,
    /// The folder of the server's data, which its own user can reach.
    pub data: PathBuf,
}

/// One load: seconds to the data in memory, to the answer, the peak of memory, and the answer.
struct Load {
    load_s: f64,
    answer_s: f64,
    peak_mb: f64,
}

impl Load {
    fn whole(&self) -> f64 {
        self.load_s + self.answer_s
    }
}

/// A way tried: its load, and the seconds and rows of each text of each question.
struct Tried {
    way: &'static str,
    load_s: f64,
    peak_mb: f64,
    answers: Vec<Vec<Option<(f64, Value)>>>,
}

/// An engine and what its ways said.
struct Engine {
    of: Option<Dialect>,
    tried: Vec<Tried>,
    errors: Vec<Value>,
}

impl Engine {
    fn name(&self) -> &'static str {
        self.of.map_or(BICRAFT, Dialect::name)
    }

    /// The fastest right text of question `q` by each way: the way, the text and the seconds from the start.
    fn best(&self, q: usize, own: &Value) -> Option<(&'static str, usize, f64)> {
        let mut all = Vec::new();
        for t in &self.tried {
            for (form, said) in t.answers.get(q).into_iter().flatten().enumerate() {
                if let Some((s, rows)) = said
                    && (self.of.is_none() || unseen::compared(own, rows) != Verdict::Different)
                {
                    all.push((t.way, form, t.load_s + s));
                }
            }
        }
        all.into_iter().min_by(|a, b| a.2.total_cmp(&b.2))
    }
}

impl Database {
    /// What the helper of the rivals and BIcraft's connector read from the environment. The user and the password are those of
    /// a server that only this machine reaches, made for the run.
    fn plan(&self, schema: &str, way: &str) -> Plan {
        let mut plan = self.whole.plan.clone();
        let uri = format!("postgresql://bench:bench@127.0.0.1:{}/postgres", self.port);
        plan.helper = "database.py";
        plan.env = [
            ("BENCH_DATABASE", uri.as_str()),
            ("BENCH_SCHEMA", schema),
            ("BENCH_WAY", way),
            ("BICRAFT_POSTGRESQL_USER", "bench"),
            ("BICRAFT_POSTGRESQL_PASSWORD", "bench"),
            ("BICRAFT_POSTGRESQL_ENCRYPT", "0"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .to_vec();
        plan
    }

    fn script(&self, schema: &str, args: &[&str]) -> Result<Value, String> {
        let plan = self.plan(schema, "");
        let mut c = Command::new(&plan.python);
        c.arg(plan.scripts.join(plan.helper)).args(args).envs(plan.env);
        json_of(c, &format!("database.py {}", args.join(" ")))
    }

    pub fn run(&self) -> Result<PathBuf, String> {
        let w = &self.whole;
        let mut c = Command::new(&w.plan.python);
        c.args([
            "-m",
            "pip",
            "install",
            "--quiet",
            "--disable-pip-version-check",
            "-r",
        ]);
        c.arg(w.plan.scripts.join("requirements-database.txt"));
        crate::run(c, "pip install -r oracles/open-bench/requirements-database.txt")?;
        let out = w.plan.work.join("sets").join(w.name()).join(FOLDER);
        std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        let kinds = w.kinds();
        w.make(&kinds)?;
        let (data, port) = (self.data.display().to_string(), self.port.to_string());
        let server = self.script("", &["server", "start", &data, &port])?;
        for (turn, kind) in kinds.iter().enumerate() {
            let file = out.join(format!("{kind}.json"));
            if file.is_file() {
                continue;
            }
            let mut said = self.measure(&w.piece(kind)?, turn)?;
            said["about"] = w.about.clone();
            said["about"]["set"] = json!(w.name());
            said["about"]["models"] = json!(kinds.len());
            said["server"] = server.clone();
            write(
                &file,
                &serde_json::to_string_pretty(&said).map_err(|e| e.to_string())?,
            )?;
            eprintln!("{} {kind}: loaded from PostgreSQL", w.name());
        }
        self.script("", &["server", "stop", &data, &port])?;
        Ok(out)
    }

    fn measure(&self, p: &Piece, turn: usize) -> Result<Value, String> {
        let dir = p.dir.as_path();
        write(&dir.join("load.json"), &Value::Array(p.load.clone()).to_string())?;
        let schema = format!("{}_{}", self.whole.name(), p.kind).replace('-', "_");
        let folder = dir.display().to_string();
        let filled = self.script(&schema, &["fill", &folder, &schema])?;
        let mut least = json!({});
        for n in LEAST {
            let runs = (0..ROUNDS.0).map(|_| {
                let said = self.script(&schema, &["least", &folder, &schema, &n.to_string()])?;
                said["s"].as_f64().ok_or("no time".to_string())
            });
            let runs = runs.collect::<Result<Vec<f64>, String>>()?;
            least[n.to_string()] = json!({"runs_s": runs, "median_s": median(&runs)});
        }

        let questions = p.asked.get(..TRIED).unwrap_or(&p.asked);
        let mut engines: Vec<Engine> = std::iter::once(None)
            .chain(self.whole.plan.rivals.iter().copied().map(Some))
            .map(|of| Engine {
                of,
                tried: Vec::new(),
                errors: Vec::new(),
            })
            .collect();
        for e in &mut engines {
            let ways: &[&'static str] = if e.of.is_none() { &OWN } else { &WAYS };
            for way in ways {
                match self.attempt(dir, e.of, &schema, way, questions) {
                    Ok(t) => e.tried.push(t),
                    Err(why) => {
                        eprintln!("  {}: {} by {way}: {why}", p.kind, e.name());
                        e.errors.push(json!({"way": way, "error": why}));
                    }
                }
            }
        }
        let answers = engines.first().and_then(|e| e.tried.first()).map(|t| &t.answers);
        let own: Vec<Value> = (0..questions.len())
            .map(|q| {
                let said = answers.and_then(|a| a.get(q)?.first()?.as_ref());
                said.map_or(Value::Null, |(_, rows)| rows.clone())
            })
            .collect();
        let alike = own.iter().enumerate().find(|(q, own)| {
            let loaded = engines.iter().filter(|e| !e.tried.is_empty());
            !own.is_null() && loaded.into_iter().all(|e| e.best(*q, own).is_some())
        });
        let (first, own) = alike.ok_or_else(|| format!("{}: no question that all answer alike", p.kind))?;
        let q = questions.get(first).ok_or("no question")?;
        let chosen: Vec<Option<(&'static str, usize, f64)>> =
            engines.iter().map(|e| e.best(first, own)).collect();

        let mut runs: Vec<Vec<Load>> = engines.iter().map(|_| Vec::new()).collect();
        for round in 0..ROUNDS.1 {
            if round >= ROUNDS.0 && settled(&runs) {
                break;
            }
            for step in 0..engines.len() {
                let at = (turn + round + step) % engines.len();
                let (Some(e), Some(Some((way, form, _))), Some(runs)) =
                    (engines.get_mut(at), chosen.get(at), runs.get_mut(at))
                else {
                    continue;
                };
                match self.load(dir, e.of, &schema, way, q, *form) {
                    Ok(l) => runs.push(l),
                    Err(why) => e.errors.push(json!({"way": way, "round": round, "error": why})),
                }
            }
        }
        let mut systems = json!({});
        for ((e, chosen), runs) in engines.iter().zip(&chosen).zip(&runs) {
            let of = |f: &dyn Fn(&Load) -> f64| runs.iter().map(f).collect::<Vec<f64>>();
            let whole = of(&Load::whole);
            let ways: Vec<Value> = e
                .tried
                .iter()
                .map(|t| json!({"way": t.way, "load_s": t.load_s, "peak_mb": t.peak_mb}))
                .collect();
            systems[e.name()] = json!({"ways": ways, "errors": e.errors, "way": chosen.map(|c| c.0), "text": chosen.map(|c| c.1),
                "runs_s": whole, "median_s": median(&whole), "load_s": of(&|l| l.load_s), "first_answer_s": of(&|l| l.answer_s),
                "peak_mb": of(&|l| l.peak_mb).into_iter().fold(0.0, f64::max)});
        }
        Ok(
            json!({"kind": p.kind, "traits": p.traits, "filled": filled, "least": least, "loading": systems,
            "first_question": q.id, "dax": q.dax}),
        )
    }

    fn start(&self, dir: &Path, of: Option<Dialect>, schema: &str, way: &str) -> Result<System, String> {
        let plan = self.plan(schema, way);
        match of {
            None => {
                // (what another process made there: a project is not written over)
                let made = dir.join(FOLDER).join(way).join("made");
                if made.is_dir() {
                    std::fs::remove_dir_all(&made).map_err(|e| format!("{}: {e}", made.display()))?;
                }
                std::fs::create_dir_all(&made).map_err(|e| format!("{}: {e}", made.display()))?;
                System::own(&plan, &dir.join(FOLDER).join(way), BICRAFT, Form::Memory)
            }
            Some(d) => System::rival(&plan, dir, d, Form::Memory),
        }
    }

    /// A way, loaded once and asked each text of each question.
    fn attempt(
        &self,
        dir: &Path,
        of: Option<Dialect>,
        schema: &str,
        way: &'static str,
        questions: &[Question],
    ) -> Result<Tried, String> {
        let mut s = self.start(dir, of, schema, way)?;
        let plan = &self.whole.plan;
        let load_s = s.load_s().ok_or("no time")?;
        let peak_mb = peak_rss(s.pid()).map_or(0.0, mb);
        let ask = |s: &mut System, q: &Question, form| {
            let said = match of {
                None => s.answer_once(plan, q).ok()?,
                Some(_) => s.ask(plan, q, form, true).ok()?,
            };
            Some((said["s"].as_f64()?, said.get("rows")?.clone()))
        };
        let mut answers = Vec::new();
        for q in questions {
            answers.push((0..q.forms(&s)).map(|form| ask(&mut s, q, form)).collect());
        }
        s.close();
        Ok(Tried {
            way,
            load_s,
            peak_mb,
            answers,
        })
    }

    /// One load that counts, in a new process.
    fn load(
        &self,
        dir: &Path,
        of: Option<Dialect>,
        schema: &str,
        way: &str,
        q: &Question,
        form: usize,
    ) -> Result<Load, String> {
        let mut s = self.start(dir, of, schema, way)?;
        let load_s = s.load_s().ok_or("no time")?;
        let answer_s = match of {
            None => s.ask_once(&self.whole.plan, q),
            Some(_) => s.ask(&self.whole.plan, q, form, false)?["s"].as_f64(),
        };
        let peak_mb = peak_rss(s.pid()).map_or(0.0, mb);
        s.close();
        Ok(Load {
            load_s,
            answer_s: answer_s.ok_or("the question was not answered")?,
            peak_mb,
        })
    }
}

/// Whether who is first is sure: the two fastest are apart, and no engine's runs differ much.
fn settled(runs: &[Vec<Load>]) -> bool {
    let times = |r: &Vec<Load>| r.iter().map(Load::whole).collect::<Vec<f64>>();
    let mut medians: Vec<f64> = runs.iter().filter_map(|r| median(&times(r))).collect();
    medians.sort_by(f64::total_cmp);
    let near = matches!(medians.as_slice(), [a, b, ..] if *b < NEAR_FIRST * a);
    !near
        && runs.iter().all(|r| {
            spread(&json!({"runs_s": times(r), "median_s": median(&times(r))})).is_none_or(|s| s <= SPREAD)
        })
}

/// The results in `dir`, in the order of the models' names.
pub fn read(dir: &Path) -> Result<Vec<Value>, String> {
    let Ok(all) = std::fs::read_dir(dir) else {
        return Ok(Vec::new());
    };
    let mut files: Vec<PathBuf> = all.flatten().map(|f| f.path()).collect();
    files.retain(|f| f.extension().is_some_and(|e| e == "json"));
    files.sort();
    files.iter().map(|f| read_json(f)).collect()
}

/// The loads of the models, each way of each engine and what counted.
pub fn table(md: &mut String, named: &[(&str, &[Value])]) {
    let names = ["bicraft", "duckdb", "polars", "datafusion"];
    let head: Vec<&str> = names.iter().map(|n| label(n)).collect();
    let _ = writeln!(
        md,
        "Loading from PostgreSQL to the first right answer, medians with their ranges, how each read, and its peak of memory. DuckDB reads by \
         Arrow here, **not by its `postgres` extension**, which its documentation gives as the way: nothing is said of who is first before it. \
         The server alone: the same columns written to nowhere, by one connection and by four.\n\n\
         | Set | Model | {} | The server alone, 1 | 4 |\n|---|---|{}",
        head.join(" | "),
        "---:|".repeat(6)
    );
    for (set, models) in named {
        for m in *models {
            let cell = |n: &&str| {
                let l = &m["loading"][*n];
                let Some(s) = l["median_s"].as_f64() else {
                    return "not loaded".to_string();
                };
                let runs: Vec<f64> = l["runs_s"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_f64)
                    .collect();
                let (low, high) = runs
                    .iter()
                    .fold((f64::INFINITY, 0.0f64), |(a, b), r| (a.min(*r), b.max(*r)));
                let peak = l["peak_mb"].as_f64().unwrap_or(0.0) / 1024.0;
                format!(
                    "{} ({} to {}), {}, {peak:.2} GB",
                    time_text(s),
                    time_text(low),
                    time_text(high),
                    str_of(l, "way")
                )
            };
            let time = |v: &Value| v.as_f64().map_or("–".into(), time_text);
            let cells: Vec<String> = names.iter().map(cell).collect();
            let _ = writeln!(
                md,
                "| {set} | {} | {} | {} | {} |",
                str_of(m, "kind"),
                cells.join(" | "),
                time(&m["least"]["1"]["median_s"]),
                time(&m["least"]["4"]["median_s"]),
            );
        }
    }
    md.push('\n');
}

/// The report of the folders `database` writes.
pub fn report(dirs: &[&str]) -> Result<String, String> {
    let mut sets = Vec::new();
    for d in dirs {
        let models = read(Path::new(d))?;
        let name = models.first().map(|m| str_of(&m["about"], "set").to_string());
        sets.push((name.ok_or_else(|| format!("{d}: no result"))?, models));
    }
    let named: Vec<(&str, &[Value])> = sets.iter().map(|(n, m)| (n.as_str(), m.as_slice())).collect();
    let mut md = String::new();
    table(&mut md, &named);
    Ok(md)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loads(times: &[f64]) -> Vec<Load> {
        let of = |t: &f64| Load {
            load_s: t / 2.0,
            answer_s: t / 2.0,
            peak_mb: 1.0,
        };
        times.iter().map(of).collect()
    }

    #[test]
    fn loads_run_again_while_who_is_first_is_not_sure() {
        assert!(settled(&[loads(&[1.0, 1.02, 1.01]), loads(&[2.0, 2.05, 2.1])]));
        // the two fastest are near one another; the runs of one differ
        assert!(!settled(&[loads(&[1.0, 1.02, 1.01]), loads(&[1.2, 1.2, 1.2])]));
        assert!(!settled(&[loads(&[1.0, 1.02, 1.01]), loads(&[2.0, 3.0, 2.1])]));
    }

    #[test]
    fn a_way_with_another_answer_is_not_the_one_that_counts() {
        let tried = |way, load_s, rows: Value| Tried {
            way,
            load_s,
            peak_mb: 0.0,
            answers: vec![vec![Some((0.1, rows))]],
        };
        let e = Engine {
            of: Some(Dialect::Polars),
            tried: vec![
                tried("connectorx-4", 1.0, json!([["a", 2.0]])),
                tried("adbc-1", 3.0, json!([["a", 1.0]])),
            ],
            errors: Vec::new(),
        };
        let best = e.best(0, &json!([["a", 1.0]]));
        assert_eq!(best.map(|b| b.0), Some("adbc-1"));
    }
}
