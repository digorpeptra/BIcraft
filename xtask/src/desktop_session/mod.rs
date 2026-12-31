//! `cargo xtask desktop-session`: everything that waits for Power BI Desktop, made ready for one
//! sitting (docs/dev/desktop-session.md).
//! Role: create report (oracle)
//!
//! ```text
//! cargo xtask desktop-session make DIR [--bin BICRAFT]    the files, the queries and the form
//! cargo xtask desktop-session again DIR [--bin BICRAFT]   file 3, from the one Desktop saved
//! cargo xtask desktop-session check DIR [--bin BICRAFT]   the answers against BIcraft's
//! ```
//!
//! The files are synthetic and made by the `bicraft-cli` under test, the one to be released. They
//! are never committed.

mod answers;
mod model;
mod pages;
mod questions;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};

use crate::oracles::{Cmds, read_json, write_json, write_text};
use questions::Question;

const USAGE: &str = "usage: cargo xtask desktop-session make|again|check DIR [--bin BICRAFT]";

/// The folder, from `DIR`, and the names in it.
const WORK: &str = ".made";
const PROJECT: &str = "1-questions";
const LARGE: &str = "2-large.pbix";
const SAVED: &str = "2-large-desktop.pbix";
const BOTH: &str = "3-both.pbix";
const FORM: &str = "answers.txt";
const REPLAY: &str = "replayed.json";

/// When a check is due.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Needed {
    Release,
    Good,
}

impl Needed {
    fn title(self) -> &'static str {
        match self {
            Needed::Release => "Before the release",
            Needed::Good => "Good to have",
        }
    }
}

pub fn cmd(args: &[String]) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let (what, dir, bin) = match a.as_slice() {
        [what, dir] => (*what, *dir, None),
        [what, dir, "--bin", bin] => (*what, *dir, Some(PathBuf::from(bin))),
        _ => return Err(USAGE.into()),
    };
    if !matches!(what, "make" | "again" | "check") {
        return Err(USAGE.into());
    }
    let dir = std::path::absolute(dir).map_err(|e| format!("{dir}: {e}"))?;
    let cli = Cli {
        bin: match bin {
            Some(b) => b,
            None => crate::doc_commands::build()?,
        },
        work: dir.join(WORK),
    };
    match what {
        "make" => make(&dir, &cli),
        "again" => again(&dir, &cli),
        _ => answers::check(&dir, &cli),
    }
}

/// The `bicraft-cli` that makes and reads the files, a new process for each request.
struct Cli {
    bin: PathBuf,
    work: PathBuf,
}

impl Cli {
    /// Runs commands on a file, or on none, and gives the results.
    fn run(&self, open: Option<&Path>, commands: Cmds) -> Result<Value, String> {
        let file = self.work.join("commands.json");
        write_json(&file, &commands.value(), 1)?;
        let mut c = Command::new(&self.bin);
        c.arg("run");
        if let Some(p) = open {
            c.arg("--open").arg(p);
        }
        c.arg("--file").arg(&file);
        let out = c.output().map_err(|e| format!("{}: {e}", self.bin.display()))?;
        let answer: Value = serde_json::from_slice(&out.stdout).unwrap_or(Value::Null);
        if out.status.success() {
            return Ok(answer);
        }
        Err(match answer.get("error") {
            Some(e) => format!("{}: {e}", answer.get("failed_command").unwrap_or(&Value::Null)),
            None => String::from_utf8_lossy(&out.stderr).trim().to_owned(),
        })
    }

    /// The answer of each query, or why it is refused, asked in one process after the other.
    fn ask(&self, file: &Path, query: &str) -> Result<Value, String> {
        let mut c = Cmds::default();
        c.c("dax.evaluate", json!({"query": query, "timeout_ms": 600_000}));
        let v = self.run(Some(file), c)?;
        first_result(&v).ok_or_else(|| "no answer".to_owned())
    }
}

/// The first result set of the last command run.
fn first_result(v: &Value) -> Option<Value> {
    let results = v.get("results").and_then(Value::as_array)?;
    let last = results.last()?;
    let last = last.get("result").unwrap_or(last);
    last.get("results")?.get(0).cloned()
}

fn project_file(dir: &Path) -> PathBuf {
    dir.join(PROJECT).join("Questions.pbip")
}

fn make(dir: &Path, cli: &Cli) -> Result<(), String> {
    if project_file(dir).exists() || dir.join(LARGE).exists() {
        return Err(format!(
            "{}: has the files of a sitting already; give another folder",
            dir.display()
        ));
    }
    for d in [dir.join(PROJECT), cli.work.clone()] {
        std::fs::create_dir_all(&d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let all = questions::all();
    // a PBIX first: the project made from it has a cache.abf
    let first = cli.work.join("Questions.pbix");
    println!("the questions' model…");
    let mut c = questions_model();
    c.c("file.save_as", json!({"path": first, "overwrite": true}));
    cli.run(None, c)?;
    let mut c = Cmds::default();
    c.c(
        "dax.set_queries",
        json!({"tabs": tabs(&all), "default_tab": Needed::Release.title()}),
    );
    c.c("file.save_as", json!({"path": project_file(dir)}));
    cli.run(Some(&first), c)?;
    println!("the large file…");
    let mut c = large_model();
    c.c(
        "file.save_as",
        json!({"path": dir.join(LARGE), "overwrite": true}),
    );
    cli.run(None, c)?;

    let queries = dir.join("queries");
    std::fs::create_dir_all(&queries).map_err(|e| format!("{}: {e}", queries.display()))?;
    for t in tabs(&all) {
        let (Some(name), Some(text)) = (t["name"].as_str(), t["text"].as_str()) else {
            continue;
        };
        write_text(&queries.join(format!("{name}.dax")), text)?;
    }
    write_text(&queries.join("Large file.dax"), &questions::large().ask)?;
    write_json(&dir.join("replay.json"), &questions::for_replay(&all), 1)?;
    write_text(&dir.join(FORM), &answers::form(&all))?;

    println!("each file opened again and asked…");
    let ours = answers::ours(dir, cli)?;
    write_json(&cli.work.join("ours.json"), &ours, 1)?;
    let moved = answers::moved(&all, &ours);
    for m in &moved {
        println!("  {m}");
    }
    println!(
        "{}\n  {} questions and {} things to look at; docs/dev/desktop-session.md is the way through",
        dir.display(),
        all.len() + questions::under_a_role().len() + 1,
        pages::looks().len()
    );
    Ok(())
}

/// The model, its answers under a role and its report.
fn questions_model() -> Cmds {
    let mut c = model::questions().commands();
    c.c(
        "measure.add",
        json!({"table": "Ask", "name": "Answer", "expression": questions::role_measure()}),
    );
    c.0.extend(pages::questions().0);
    c
}

fn large_model() -> Cmds {
    let mut c = model::large().commands();
    c.0.extend(pages::large().0);
    c
}

/// The query tabs of the project: one for the questions asked together, one for each asked alone.
fn tabs(all: &[Question]) -> Vec<Value> {
    let together = [Needed::Release, Needed::Good]
        .map(|n| json!({"name": n.title(), "text": questions::together(all, n)}));
    let alone = all
        .iter()
        .filter(|q| q.alone)
        .map(|q| json!({"name": q.id, "text": q.ask}));
    together.into_iter().chain(alone).collect()
}

/// File 3: what Desktop saved, edited by BIcraft, so that blocks of both are in one file.
fn again(dir: &Path, cli: &Cli) -> Result<(), String> {
    let saved = dir.join(SAVED);
    if !saved.exists() {
        return Err(format!(
            "{}: save file 2 under this name in Desktop first",
            saved.display()
        ));
    }
    let mut c = Cmds::default();
    c.c(
        "table.import",
        json!({"name": "Added", "m": "Table.FromList({1..200000}, (i) => {i, Number.Mod(i * 1103515245, 2147483647)}, type table [Line = Int64.Type, Code = Int64.Type])"}),
    );
    c.c(
        "measure.add",
        json!({"table": "Added", "name": "Same as Lines", "expression": "COUNTROWS(Added) * 5", "format_string": "#,0"}),
    );
    c.c("page.add", json!({"display_name": "Both", "key": "Both"}));
    for (n, field) in ["[Lines]", "[Same as Lines]"].into_iter().enumerate() {
        c.c(
            "visual.add",
            json!({"page": "Both", "visual_type": "card", "x": 16 + n * 400, "y": 16, "width": 380, "height": 200,
                   "fields": [{"role": "Values", "field": field}]}),
        );
    }
    c.c("file.save_as", json!({"path": dir.join(BOTH), "overwrite": true}));
    cli.run(Some(&saved), c)?;
    let (before, after) = (
        cli.ask(&dir.join(LARGE), &questions::large().ask),
        cli.ask(&dir.join(BOTH), &questions::large().ask),
    );
    if before != after {
        return Err(format!(
            "{BOTH} does not have the values of {LARGE}: {after:?} for {before:?}"
        ));
    }
    println!(
        "{}: the values of {LARGE}, and one table more. Open it in Desktop.",
        dir.join(BOTH).display()
    );
    Ok(())
}

/// What was read of a file written by a sitting before, if any.
fn kept(cli: &Cli) -> Result<Value, String> {
    read_json(&cli.work.join("ours.json"))
}
