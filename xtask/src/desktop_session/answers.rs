//! The form of the Desktop session, and its answers read back and compared with BIcraft's.
//! Role: compare query (oracle)

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value, json};

use super::questions::{self, Question, REFUSED, meaning};
use super::{Cli, FORM, LARGE, Needed, REPLAY, SAVED, kept, pages, project_file};
use crate::oracles::{Cmds, read_json, stable_name};

const ROLE: &str = "Under the role Reader";
const LARGE_TITLE: &str = "Large file";
const LOOKED: &str = "Looked at";

/// The form to fill in: a heading for each thing to paste, a line for each thing to look at.
pub fn form(all: &[Question]) -> String {
    let mut out = String::from(
        "# The answers of the Desktop session (docs/dev/desktop-session.md).\n\
         # Under each == heading, paste what Copy gives: the grid with its headers, or the error.\n\
         # Lines that start with # are not read.\n\nDesktop version =\n",
    );
    let mut heading = |t: &str, note: &str| out.push_str(&format!("\n== {t}\n# {note}\n"));
    heading(Needed::Release.title(), "the grid of the first tab");
    for q in all.iter().filter(|q| q.alone) {
        heading(q.id, q.about);
    }
    heading(
        ROLE,
        "the table of the page Under a role, by Export data (the .csv opened as text), or its rows copied",
    );
    heading(LARGE_TITLE, "the grid of queries/Large file.dax, asked of file 2");
    heading(Needed::Good.title(), "the grid of the second tab");
    heading(LOOKED, "a letter after each =; more words after it if need be");
    for l in pages::looks() {
        let choices: Vec<String> = l.choices.iter().map(|(c, t, _)| format!("{c} {t}")).collect();
        out.push_str(&format!(
            "# {}{}: {}\n{} =\n",
            l.what,
            if l.needed == Needed::Good {
                " (good to have)"
            } else {
                ""
            },
            choices.join(" / "),
            l.id
        ));
    }
    out
}

/// The sections of a filled form, by heading; what comes before the first is under "".
fn sections(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut at = String::new();
    for line in text.trim_start_matches('\u{feff}').lines() {
        if let Some(t) = line.strip_prefix("== ") {
            at = t.trim().to_owned();
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            out.entry(at.clone()).or_default().push(line.to_owned());
        }
    }
    out
}

/// The first two cells of a copied (tabs) or exported (commas) row.
fn cells(line: &str) -> (String, String) {
    let sep = if line.contains('\t') { '\t' } else { ',' };
    let (a, b) = line.split_once(sep).unwrap_or((line, ""));
    let plain = |c: &str| {
        let c = c.trim();
        c.strip_prefix('"')
            .and_then(|c| c.strip_suffix('"'))
            .unwrap_or(c)
            .replace("\"\"", "\"")
    };
    (plain(a), plain(b))
}

/// What a query asked alone gave, from what was pasted: its value, its columns where it has no
/// row, or that it was refused.
fn lone(lines: &[String]) -> String {
    let head = lines.first().map(String::as_str).unwrap_or_default();
    let columns: Vec<String> = head.split('\t').map(|c| c.trim().replace('\'', "")).collect();
    if !columns.iter().all(|c| c == "v" || c.ends_with(']')) {
        return REFUSED.to_owned();
    }
    match lines.get(1) {
        Some(row) => row.trim().trim_matches('"').to_owned(),
        None => format!("columns: {}", columns.join(", ")),
    }
}

/// Every answer found in a filled form, by the id of its question.
pub fn read(all: &[Question], text: &str) -> BTreeMap<String, String> {
    let sections = sections(text);
    let mut out = BTreeMap::new();
    for title in [Needed::Release.title(), Needed::Good.title(), ROLE, LARGE_TITLE] {
        for line in sections.get(title).into_iter().flatten() {
            let (id, answer) = cells(line);
            out.insert(id, answer);
        }
    }
    for q in all.iter().filter(|q| q.alone) {
        if let Some(lines) = sections.get(q.id) {
            out.insert(q.id.to_owned(), lone(lines));
        }
    }
    for line in sections.get(LOOKED).into_iter().chain(sections.get("")).flatten() {
        if let Some((id, said)) = line.split_once('=')
            && !said.trim().is_empty()
        {
            out.insert(id.trim().to_owned(), said.trim().to_owned());
        }
    }
    out
}

/// The answers of `replay.ps1`, in the order of `replay.json`.
pub fn replayed(all: &[Question], v: &Value) -> BTreeMap<String, String> {
    let given = v.get("queries").and_then(Value::as_array);
    let mut out = BTreeMap::new();
    for (q, g) in all.iter().zip(given.into_iter().flatten()) {
        out.insert(q.id.to_owned(), answer_of(g.pointer("/results/0")));
    }
    out
}

/// The one value of a result set, or its columns where it has no row.
fn answer_of(set: Option<&Value>) -> String {
    let Some(set) = set else { return REFUSED.to_owned() };
    let row = set.pointer("/rows/0");
    let value = match row {
        Some(Value::Object(m)) => m.values().next(),
        Some(Value::Array(a)) => a.first(),
        _ => {
            let names = set.get("columns").and_then(Value::as_array).into_iter().flatten();
            let names: Vec<String> = names
                .filter_map(|c| c.get("name").and_then(Value::as_str))
                .map(|c| c.replace('\'', ""))
                .collect();
            return format!("columns: {}", names.join(", "));
        }
    };
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
        None => String::new(),
    }
}

/// BIcraft's answers to everything, asked of the files as they are on the disk.
pub fn ours(dir: &Path, cli: &Cli) -> Result<Value, String> {
    let all = questions::all();
    let mut out = Map::new();
    let project = project_file(dir);
    let mut keep = |set: &Value| {
        for r in set.get("rows").and_then(Value::as_array).into_iter().flatten() {
            let cell = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
            out.insert(cell("[Id]"), json!(cell("[Answer]")));
        }
    };
    for needed in [Needed::Release, Needed::Good] {
        keep(&cli.ask(&project, &questions::together(&all, needed))?);
    }
    keep(&cli.ask(&dir.join(LARGE), &questions::large().ask)?);
    for q in all.iter().filter(|q| q.alone) {
        let set = cli.ask(&project, &q.ask).ok();
        out.insert(q.id.to_owned(), json!(answer_of(set.as_ref())));
    }
    let mut c = Cmds::default();
    c.c("view.interact", json!({"action": "view_as", "roles": ["Reader"]}));
    c.c(
        "visual.rows",
        json!({"page": pages::ROLE, "visual": stable_name(&format!("{}/v0", stable_name(pages::ROLE)))}),
    );
    let v = cli.run(Some(&project), c)?;
    let rows = v
        .pointer("/results/1/result/data/rows")
        .or_else(|| v.pointer("/results/1/data/rows"));
    for r in rows.and_then(Value::as_array).into_iter().flatten() {
        if let (Some(id), Some(a)) = (r.get(0).and_then(Value::as_str), r.get(1).and_then(Value::as_str)) {
            out.insert(id.to_owned(), json!(a));
        }
    }
    Ok(Value::Object(out))
}

/// The questions BIcraft no longer answers as this program says.
pub fn moved(all: &[Question], ours: &Value) -> Vec<String> {
    all.iter()
        .chain(&questions::under_a_role())
        .filter_map(|q| {
            let now = ours.get(q.id).and_then(Value::as_str).unwrap_or("nothing");
            (now != q.ours).then(|| {
                format!(
                    "{}: BIcraft answers {now:?} now, {:?} when the session was written",
                    q.id, q.ours
                )
            })
        })
        .collect()
}

pub fn check(dir: &Path, cli: &Cli) -> Result<(), String> {
    let all = questions::all();
    let ours = kept(cli)?;
    let mut said = match std::fs::read_to_string(dir.join(FORM)) {
        Ok(t) => read(&all, &t),
        Err(e) => return Err(format!("{FORM}: {e}")),
    };
    let replay = dir.join(REPLAY);
    if replay.exists() {
        for (id, a) in replayed(&all, &read_json(&replay)?) {
            said.entry(id).or_insert(a);
        }
    }
    println!(
        "Power BI Desktop {}\n",
        said.get("Desktop version")
            .map_or("(version not written)", String::as_str)
    );
    let (mut unlike, mut missing) = (0, 0);
    for needed in [Needed::Release, Needed::Good] {
        println!("{}", needed.title());
        for q in all
            .iter()
            .chain(&questions::under_a_role())
            .filter(|q| q.needed == needed)
        {
            let Some(a) = said.get(q.id) else {
                missing += usize::from(needed == Needed::Release);
                println!("  ?  {}: no answer", q.id);
                continue;
            };
            unlike += usize::from(a != q.ours);
            println!(
                "  {}  {} = {a}\n       {}\n       {}",
                if a == q.ours { "=" } else { "≠" },
                q.id,
                q.about,
                meaning(q, a)
            );
        }
        if needed == Needed::Release {
            for (id, want) in ours
                .as_object()
                .into_iter()
                .flatten()
                .filter(|(id, _)| large_id(id))
            {
                let a = said.get(id).map(String::as_str);
                missing += usize::from(a.is_none());
                unlike += usize::from(a.is_some() && a != want.as_str());
                println!(
                    "  {}  large file, {id}: {} (BIcraft {})",
                    mark(a, want),
                    a.unwrap_or("no answer"),
                    want.as_str().unwrap_or_default()
                );
            }
        }
        for l in pages::looks().iter().filter(|l| l.needed == needed) {
            let letter = said
                .get(l.id)
                .and_then(|s| s.chars().next())
                .map(|c| c.to_ascii_uppercase());
            let choice = l.choices.iter().find(|(c, _, _)| Some(*c) == letter);
            let Some((c, text, means)) = choice else {
                missing += usize::from(needed == Needed::Release);
                println!("  ?  {}: not looked at", l.id);
                continue;
            };
            unlike += usize::from(*c != 'A');
            println!(
                "  {}  {} = {text}\n       {}\n       {means}",
                if *c == 'A' { "=" } else { "≠" },
                l.id,
                l.what
            );
        }
        println!();
    }
    let saved = dir.join(SAVED);
    if saved.exists() {
        let set = cli.ask(&saved, &questions::large().ask)?;
        let same = set
            .get("rows")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .all(|r| {
                let id = r.get("[Id]").and_then(Value::as_str).unwrap_or_default();
                ours.get(id) == r.get("[Answer]")
            });
        unlike += usize::from(!same);
        println!(
            "The file Desktop saved, read by BIcraft: {}",
            if same { "the same values" } else { "OTHER VALUES" }
        );
    }
    println!("{unlike} not as BIcraft; {missing} still to do before the release");
    Ok(())
}

/// The ids of the answers of the large file.
fn large_id(id: &str) -> bool {
    matches!(
        id,
        "lines" | "codes" | "weights" | "texts" | "last-text" | "G907-sum" | "G907-days"
    )
}

fn mark(a: Option<&str>, want: &Value) -> &'static str {
    match a {
        None => "?",
        Some(a) if Some(a) == want.as_str() => "=",
        Some(_) => "≠",
    }
}
