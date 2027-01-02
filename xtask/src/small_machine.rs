//! `cargo xtask small-machine`: BIcraft's commands on large files with little memory and few cores
//! (docs/dev/benches.md, "Large files on a small machine").
//!
//! - `gen --out DIR [--rows N | --wide COLUMNS | --texts N | --long N | --many TABLES]`: the engine bench's
//!   star schema, a table of many columns, of long texts, long and narrow, or many tables, as CSV files, `DIR/build.json` (the commands that build
//!   `DIR/bench.pbix` from them) and `DIR/queries.json`;
//! - `run --bin EXE --dir DIR [--memory 1G,2G,none] [--cores 1] [--only load,open]`: each operation in a
//!   fresh process, in a memory cgroup of its own (swap left out) and on `--cores` cores: its
//!   time, its peak resident memory, and how it ended: `ok`, `refused` (its own message), or `KILLED` (the
//!   kernel's out-of-memory killer, a signal). A killed operation fails the command. With `--app EXE`, the
//!   operation `window` is the desktop app under `Xvfb`: a report opened, edited and saved by the buttons' code.
//!
//! Linux, as root (the cgroups, v1 or v2, are made under `/sys/fs/cgroup`); `none` needs neither.
//!
//! Role: measure memory (cli)

use std::fmt::Write as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::engine_bench::{csv_file, m_csv, num, opt, peak_rss, plain_dir, read_json, splitmix, write};

const USAGE: &str = "\
usage: cargo xtask small-machine <step>   (Linux; docs/dev/benches.md, Large files on a small machine)
  gen --out DIR [--rows N | --wide COLUMNS [--wide-rows N] | --texts N | --long N | --many TABLES [--many-rows N]]
                              the engine bench's star schema of N rows, a table of COLUMNS columns, one of N
                              long texts, one of N rows of two columns, or TABLES tables, with the commands
                              that build DIR/bench.pbix
  run --bin EXE --dir DIR [--app EXE] [--memory 1G,2G,none] [--cores 1] [--only load,open,...] [--json FILE]
                              each operation in a fresh process of that much memory and that many cores
                              (as root): time, peak memory, ok, refused or KILLED";

pub fn cmd(args: &[String]) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    match a.first().copied() {
        Some("gen") => {
            let out = Path::new(opt(&a, "--out").ok_or("--out DIR is required")?);
            if let Some(n) = num(&a, "--wide")? {
                return wide(out, n, num(&a, "--wide-rows")?.unwrap_or(200_000));
            }
            if let Some(n) = num(&a, "--texts")? {
                return texts(out, n);
            }
            if let Some(n) = num(&a, "--long")? {
                return long(out, n);
            }
            if let Some(n) = num(&a, "--many")? {
                return many(out, n, num(&a, "--many-rows")?.unwrap_or(100_000));
            }
            star(out, num(&a, "--rows")?.unwrap_or(1_000_000))
        }
        Some("run") => run(&a),
        _ => Err(USAGE.into()),
    }
}

// ---------------------------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------------------------

/// The star schema of `cargo xtask engine-bench gen`, with queries of each shape.
fn star(out: &Path, rows: u64) -> Result<(), String> {
    crate::engine_bench::cmd(&[
        "gen".into(),
        "--rows".into(),
        rows.to_string(),
        "--out".into(),
        out.display().to_string(),
    ])?;
    let queries = json!([
        "EVALUATE ROW(\"CA\", [CA], \"Clients\", [Nb clients])",
        "EVALUATE SUMMARIZECOLUMNS(Magasin[Magasin], Produit[Categorie], \"CA\", [CA]) ORDER BY Magasin[Magasin], Produit[Categorie]",
        "EVALUATE TOPN(501, SUMMARIZECOLUMNS(Ventes[ClientKey], \"CA\", [CA]), [CA], DESC, Ventes[ClientKey], ASC) ORDER BY [CA] DESC, Ventes[ClientKey]",
        "EVALUATE ROW(\"CA\", SUMX(Ventes, Ventes[Quantite] * RELATED(Produit[PrixCatalogue])))",
        "EVALUATE TOPN(100, Ventes, Ventes[Montant], DESC, Ventes[ClientKey], ASC, Ventes[Date], ASC) ORDER BY Ventes[Montant] DESC",
    ]);
    write(&out.join("queries.json"), &queries.to_string())?;
    write(
        &out.join("shape.json"),
        &json!({"table": "Ventes", "column": "[Quantite] * 2", "fields": ["Ventes[ClientKey]", "[CA]"]})
            .to_string(),
    )
}

/// A table of `columns` columns (a key, then whole numbers, amounts, short texts and dates in turn).
fn wide(out: &Path, columns: u64, rows: u64) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let out = plain_dir(out)?;
    let name = |c: u64| if c == 0 { "Id".into() } else { format!("C{c:03}") };
    let names: Vec<String> = (0..columns).map(name).collect();
    csv_file(&out.join("Large.csv"), &names.join(","), rows, |k, s| {
        let _ = write!(s, "{k}");
        for c in 1..columns {
            let r = splitmix(k.wrapping_mul(0x1_0001).wrapping_add(c));
            let _ = match c % 4 {
                0 => write!(s, ",{}", r % 10_000),
                1 => write!(s, ",{}.{:02}", r % 1_000, (r >> 32) % 100),
                2 => write!(s, ",T{:03}", r % 500),
                _ => write!(
                    s,
                    ",20{:02}-{:02}-{:02}",
                    20 + r % 5,
                    1 + (r >> 8) % 12,
                    1 + (r >> 16) % 28
                ),
            };
        }
    })?;
    let types: Vec<(&str, &str)> = (0..columns)
        .zip(&names)
        .map(|(c, n)| {
            let ty = match c % 4 {
                0 => "Int64.Type",
                1 => "Currency.Type",
                2 => "type text",
                _ => "type date",
            };
            (n.as_str(), ty)
        })
        .collect();
    let queries = json!([
        "EVALUATE ROW(\"n\", COUNTROWS(Large), \"s\", SUM(Large[C001]))",
        "EVALUATE SUMMARIZECOLUMNS(Large[C002], \"s\", SUM(Large[C001])) ORDER BY Large[C002]",
        "EVALUATE TOPN(100, Large, Large[Id], ASC) ORDER BY Large[Id]",
    ]);
    single(&out, "Large", &types, &queries, "[C004] * 2")
}

/// A table of `rows` texts of 100 to 500 characters, nearly all distinct, beside a key and a category.
fn texts(out: &Path, rows: u64) -> Result<(), String> {
    const WORDS: [&str; 16] = [
        "livraison",
        "client",
        "retard",
        "facture",
        "colis",
        "remboursement",
        "adresse",
        "produit",
        "magasin",
        "commande",
        "garantie",
        "service",
        "contrat",
        "agence",
        "dossier",
        "relance",
    ];
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let out = plain_dir(out)?;
    csv_file(&out.join("Notes.csv"), "Id,Categorie,Texte", rows, |k, s| {
        let mut r = splitmix(k);
        let _ = write!(s, "{k},Cat{:02},note {k}", r % 40);
        for _ in 0..(12 + (r >> 20) % 45) {
            r = splitmix(r);
            s.push(' ');
            s.push_str(WORDS.get((r % 16) as usize).copied().unwrap_or_default());
        }
    })?;
    let types = [
        ("Id", "Int64.Type"),
        ("Categorie", "type text"),
        ("Texte", "type text"),
    ];
    let queries = json!([
        "EVALUATE ROW(\"n\", COUNTROWS(Notes), \"d\", DISTINCTCOUNT(Notes[Texte]))",
        "EVALUATE SUMMARIZECOLUMNS(Notes[Categorie], \"l\", SUMX(Notes, LEN(Notes[Texte]))) ORDER BY Notes[Categorie]",
        "EVALUATE TOPN(100, Notes, Notes[Id], ASC) ORDER BY Notes[Id]",
    ]);
    single(&out, "Notes", &types, &queries, "[Id] * 2")
}

/// A table of `rows` rows and two columns: a sensor of 5,000 and its reading, one of 20,000 amounts.
fn long(out: &Path, rows: u64) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let out = plain_dir(out)?;
    csv_file(&out.join("Mesures.csv"), "Capteur,Valeur", rows, |k, s| {
        let r = splitmix(k);
        let _ = write!(s, "{},{}.{:02}", r % 5_000, (r >> 20) % 200, (r >> 40) % 100);
    })?;
    let types = [("Capteur", "Int64.Type"), ("Valeur", "Currency.Type")];
    let queries = json!([
        "EVALUATE ROW(\"n\", COUNTROWS(Mesures), \"s\", SUM(Mesures[Valeur]))",
        "EVALUATE TOPN(100, SUMMARIZECOLUMNS(Mesures[Capteur], \"s\", SUM(Mesures[Valeur])), [s], DESC, Mesures[Capteur], ASC) ORDER BY [s] DESC, Mesures[Capteur]",
    ]);
    let m = m_csv(&out.join("Mesures.csv"), &types);
    let shape = json!({"table": "Mesures", "column": "[Capteur] * 2",
        "fields": ["Mesures[Capteur]", "[Lignes]"]});
    model_files(&out, &[("Mesures".into(), m)], &queries, &shape)
}

/// `tables` tables of `rows` rows, each of a key, an amount, a label and a day.
fn many(out: &Path, tables: u64, rows: u64) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let out = plain_dir(out)?;
    let types = [
        ("Id", "Int64.Type"),
        ("Montant", "Currency.Type"),
        ("Libelle", "type text"),
        ("Jour", "type date"),
    ];
    let mut models = Vec::new();
    for t in 0..tables.max(1) {
        let name = format!("T{t:03}");
        let file = out.join(format!("{name}.csv"));
        csv_file(&file, "Id,Montant,Libelle,Jour", rows, |k, s| {
            let r = splitmix(k.wrapping_mul(1_009).wrapping_add(t));
            let _ = write!(
                s,
                "{k},{}.{:02},Libelle {:05},20{:02}-{:02}-{:02}",
                r % 2_000,
                (r >> 32) % 100,
                (r >> 12) % (1_000 + t * 100),
                20 + r % 5,
                1 + (r >> 8) % 12,
                1 + (r >> 16) % 28
            );
        })?;
        models.push((name, m_csv(&file, &types)));
    }
    let queries = json!([
        "EVALUATE ROW(\"n\", COUNTROWS(T000), \"s\", SUM(T000[Montant]))",
        "EVALUATE SUMMARIZECOLUMNS(T000[Jour], \"s\", SUM(T000[Montant])) ORDER BY T000[Jour]",
    ]);
    let shape = json!({"table": "T000", "column": "[Id] * 2", "fields": ["T000[Jour]", "[Lignes]"]});
    model_files(&out, &models, &queries, &shape)
}

/// The build commands, queries and shape of a model of one table.
fn single(
    out: &Path,
    table: &str,
    types: &[(&str, &str)],
    queries: &Value,
    column: &str,
) -> Result<(), String> {
    let m = m_csv(&out.join(format!("{table}.csv")), types);
    let first = types.get(1).map_or("Id", |t| t.0);
    let fields = [
        format!("{table}[Id]"),
        format!("{table}[{first}]"),
        "[Lignes]".into(),
    ];
    let shape = json!({"table": table, "column": column, "fields": fields});
    model_files(out, &[(table.into(), m)], queries, &shape)
}

/// The build commands of a model of `tables` (name, query) with a measure and a table visual over
/// the first, its queries and its shape.
fn model_files(
    out: &Path,
    tables: &[(String, String)],
    queries: &Value,
    shape: &Value,
) -> Result<(), String> {
    let root = out.display().to_string();
    let first = tables.first().map_or("", |t| t.0.as_str());
    let fields = shape.get("fields").and_then(Value::as_array).cloned();
    let values: Vec<Value> = fields
        .unwrap_or_default()
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let mut build = vec![json!({"command": "model.new", "params": {"name": "Bench", "culture": "en-US"}})];
    build.extend(tables.iter().map(
        |(name, m)| json!({"command": "table.import", "params": {"name": name, "m": m, "data_root": root}}),
    ));
    build.extend([
        json!({"command": "measure.add", "params": {"table": first, "name": "Lignes",
            "expression": format!("COUNTROWS({first})")}}),
        json!({"command": "report.new", "params": {}}),
        json!({"command": "page.add", "params": {"display_name": "Page"}}),
        json!({"command": "visual.add", "params": {"page": "Page", "visual_type": "tableEx", "x": 20, "y": 20,
            "width": 600, "height": 400, "fields": values}}),
        json!({"command": "file.save_as", "params": {"path": out.join("bench.pbix").display().to_string(),
            "overwrite": true, "data_root": root}}),
    ]);
    write(&out.join("build.json"), &Value::Array(build).to_string())?;
    write(&out.join("queries.json"), &queries.to_string())?;
    write(&out.join("shape.json"), &shape.to_string())
}

// ---------------------------------------------------------------------------------------------
// Runs
// ---------------------------------------------------------------------------------------------

/// The operations, in the order they run.
const OPS: [&str; 14] = [
    "load", "open", "query", "export", "pdf", "save", "column", "table", "refresh", "project", "undo",
    "diff", "vpax", "redact",
];

/// The desktop app, with `--app`.
const WINDOW: &str = "window";

/// How long the app may take to start, and a step of its control channel.
const PATIENCE: Duration = Duration::from_secs(120);

/// How an operation ended.
struct Outcome {
    verdict: &'static str,
    seconds: f64,
    peak: Option<u64>,
    said: String,
}

fn run(a: &[&str]) -> Result<(), String> {
    let bin = std::fs::canonicalize(opt(a, "--bin").ok_or("--bin EXE is required")?)
        .map_err(|e| format!("--bin: {e}"))?;
    let dir = plain_dir(Path::new(opt(a, "--dir").ok_or("--dir DIR is required")?))?;
    let app = opt(a, "--app").map(std::fs::canonicalize).transpose();
    let app = app.map_err(|e| format!("--app: {e}"))?;
    let cores = num(a, "--cores")?.unwrap_or(1).max(1);
    let only: Option<Vec<&str>> = opt(a, "--only").map(|o| o.split(',').collect());
    let mut killed = 0;
    let mut all = Vec::new();
    println!(
        "| Operation | Memory | Cores | Ended | Time | Peak memory | Said |\n|---|---:|---:|---|---:|---:|---|"
    );
    for memory in opt(a, "--memory").unwrap_or("1G,2G,none").split(',') {
        let limit = size(memory)?;
        for op in OPS
            .iter()
            .chain(app.iter().map(|_| &WINDOW))
            .filter(|o| only.as_ref().is_none_or(|l| l.contains(*o)))
        {
            let work = dir.join(format!("work-{}", std::process::id()));
            std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
            let r = match &app {
                Some(app) if *op == WINDOW => window(&bin, app, &dir, &work, limit, cores),
                _ => command(op, &dir, &work).and_then(|args| in_group(&bin, &args, &work, limit, cores)),
            };
            let _ = std::fs::remove_dir_all(&work);
            let r = r?;
            killed += usize::from(r.verdict == "KILLED");
            println!(
                "| {op} | {memory} | {cores} | {} | {:.2} s | {} | {} |",
                r.verdict,
                r.seconds,
                r.peak.map_or("?".into(), |p| format!("{} MB", p >> 20)),
                r.said
            );
            all.push(
                json!({"op": op, "memory": memory, "cores": cores, "ended": r.verdict,
                "seconds": r.seconds, "peak": r.peak, "said": r.said}),
            );
        }
    }
    if let Some(f) = opt(a, "--json") {
        write(Path::new(f), &Value::Array(all).to_string())?;
    }
    if killed > 0 {
        return Err(format!("{killed} operations were killed"));
    }
    Ok(())
}

/// `1G`, `512M`; `none`: no limit.
fn size(text: &str) -> Result<Option<u64>, String> {
    if text == "none" {
        return Ok(None);
    }
    let (digits, shift) = match (text.strip_suffix('G'), text.strip_suffix('M')) {
        (Some(d), _) => (d, 30),
        (None, Some(d)) => (d, 20),
        _ => return Err(format!("--memory `{text}`: a size such as 1G or 512M, or none")),
    };
    let n: u64 = digits.parse().map_err(|_| format!("--memory `{text}`"))?;
    n.checked_mul(1 << shift)
        .map(Some)
        .ok_or_else(|| format!("--memory `{text}`"))
}

/// The arguments of `bicraft-cli` for one operation; files it changes are copies in `work`.
fn command(op: &str, dir: &Path, work: &Path) -> Result<Vec<String>, String> {
    let pbix = dir.join("bench.pbix");
    let shape = read_json(&dir.join("shape.json"))?;
    let of = |k: &str| {
        shape
            .get(k)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let s = |p: &Path| p.display().to_string();
    let copy = || -> Result<String, String> {
        let to = work.join("copy.pbix");
        std::fs::copy(&pbix, &to).map_err(|e| format!("{}: {e}", pbix.display()))?;
        Ok(s(&to))
    };
    let steps = |open: Option<String>, steps: Value| -> Result<Vec<String>, String> {
        let file = work.join("steps.json");
        write(&file, &steps.to_string())?;
        let mut v = vec!["run".to_string()];
        if let Some(o) = open {
            v.extend(["--open".into(), o]);
        }
        v.extend(["--file".into(), s(&file)]);
        Ok(v)
    };
    match op {
        "load" => {
            let mut build = read_json(&dir.join("build.json"))?;
            if let Some(p) = build
                .as_array_mut()
                .and_then(|b| b.last_mut())
                .and_then(|b| b.pointer_mut("/params/path"))
            {
                *p = json!(s(&work.join("loaded.pbix")));
            }
            steps(None, build)
        }
        "open" => Ok(vec!["inspect".into(), s(&pbix)]),
        "query" => {
            let q = read_json(&dir.join("queries.json"))?;
            let q = q.as_array().cloned().unwrap_or_default();
            let list: Vec<Value> = q
                .iter()
                .map(|q| json!({"command": "dax.evaluate", "params": {"query": q, "timeout_ms": 600_000}}))
                .collect();
            steps(Some(s(&pbix)), Value::Array(list))
        }
        // a table of the shape's fields, added to the first page of the open report
        "export" => {
            let fields: Vec<Value> = shape
                .get("fields")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|f| json!({"role": "Values", "field": f}))
                .collect();
            steps(
                Some(s(&pbix)),
                json!([
                    {"command": "page.add", "params": {"display_name": "Export"}},
                    {"command": "visual.add", "params": {"page": "Export", "visual_type": "tableEx",
                        "x": 20, "y": 20, "width": 600, "height": 400, "fields": fields}},
                    {"command": "visual.export_data", "params": {"page": "Export", "visual": {"$ref": "1.visual"},
                        "out": s(&work.join("export.csv"))}},
                ]),
            )
        }
        "pdf" => Ok(vec![
            "export-pdf".into(),
            s(&pbix),
            "--out".into(),
            s(&work.join("report.pdf")),
        ]),
        "save" => steps(
            Some(copy()?),
            json!([
                {"command": "measure.add", "params": {"table": of("table"), "name": "Une de plus", "expression": "1"}},
                {"command": "file.save", "params": {}},
            ]),
        ),
        "column" => steps(
            Some(copy()?),
            json!([
                {"command": "column.add", "params": {"table": of("table"), "name": "Calcul", "expression": of("column")}},
                {"command": "file.save", "params": {"data_root": s(dir)}},
            ]),
        ),
        // a calculated table of every row, and of that column
        "table" => steps(
            Some(copy()?),
            json!([
                {"command": "table.add", "params": {"name": "Copie", "partition": {"source_type": "calculated",
                    "expression": format!("ADDCOLUMNS({}, \"Calcul\", {})", of("table"), of("column"))}}},
                {"command": "file.save", "params": {"data_root": s(dir)}},
            ]),
        ),
        "refresh" => Ok(vec!["refresh".into(), copy()?, "--data-root".into(), s(dir)]),
        "project" => Ok(vec!["convert".into(), s(&pbix), s(&work.join("projet.pbip"))]),
        // the rows a save dropped, back and saved again
        "undo" => {
            let mut args = steps(
                Some(copy()?),
                json!([
                    {"command": "table.remove", "params": {"name": of("table"), "force": true}},
                    {"command": "file.save", "params": {}},
                    {"command": "edit.undo", "params": {}},
                    {"command": "file.save", "params": {}},
                    {"command": "dax.evaluate",
                        "params": {"query": format!("EVALUATE ROW(\"n\", COUNTROWS({}))", of("table"))}},
                ]),
            )?;
            // (an undo is no step of a batch)
            args.push("--no-atomic".into());
            Ok(args)
        }
        "diff" => steps(
            None,
            json!([{"command": "file.diff", "params": {"a": s(&pbix), "b": copy()?}}]),
        ),
        "vpax" => steps(
            Some(s(&pbix)),
            json!([{"command": "model.export_vpax", "params": {"path": s(&work.join("model.vpax"))}}]),
        ),
        "redact" => steps(
            None,
            json!([{"command": "file.redact", "params": {"path": s(&pbix), "out": s(&work.join("redacted.pbix"))}}]),
        ),
        _ => Err(format!("no operation `{op}`")),
    }
}

/// A memory cgroup, removed when dropped.
struct Group {
    dir: PathBuf,
    v2: bool,
}

impl Group {
    fn new(limit: u64) -> Result<Self, String> {
        let v1 = Path::new("/sys/fs/cgroup/memory");
        let v2 = !v1.is_dir();
        let base = if v2 { Path::new("/sys/fs/cgroup") } else { v1 };
        let g = Group {
            dir: base.join(format!("bicraft-small-{}", std::process::id())),
            v2,
        };
        let e = |e: std::io::Error| format!("{}: {e} (needs root)", g.dir.display());
        std::fs::create_dir_all(&g.dir).map_err(e)?;
        let set = |name: &str, v: String| std::fs::write(g.dir.join(name), v).map_err(e);
        if v2 {
            set("memory.max", limit.to_string())?;
            let _ = set("memory.swap.max", "0".into());
        } else {
            set("memory.limit_in_bytes", limit.to_string())?;
            let _ = set("memory.swappiness", "0".into());
        }
        Ok(g)
    }

    /// The processes in it now.
    fn processes(&self) -> Vec<u32> {
        let list = std::fs::read_to_string(self.dir.join("cgroup.procs")).unwrap_or_default();
        list.lines().filter_map(|l| l.trim().parse().ok()).collect()
    }

    fn kills(&self) -> u64 {
        let file = if self.v2 {
            "memory.events"
        } else {
            "memory.oom_control"
        };
        std::fs::read_to_string(self.dir.join(file))
            .unwrap_or_default()
            .lines()
            .find_map(|l| l.strip_prefix("oom_kill ")?.trim().parse().ok())
            .unwrap_or(0)
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(&self.dir);
    }
}

/// `app` opens the report in a window, adds a measure, saves and draws it, asked by its control channel
/// (docs/dev/interface.md, "The control channel"); only the app is in the memory group.
fn window(
    bin: &Path,
    app: &Path,
    dir: &Path,
    work: &Path,
    limit: Option<u64>,
    cores: u64,
) -> Result<Outcome, String> {
    let shape = read_json(&dir.join("shape.json"))?;
    let (file, control) = (work.join("copy.pbix"), work.join("control.json"));
    let from = dir.join("bench.pbix");
    std::fs::copy(&from, &file).map_err(|e| format!("{}: {e}", from.display()))?;
    let screen = crate::dist::Xvfb::start()?.ok_or("the window needs Xvfb")?;
    let group = limit.map(Group::new).transpose()?;
    let t = Instant::now();
    let err = work.join("stderr");
    let to = std::fs::File::create(&err).map_err(|e| format!("{}: {e}", err.display()))?;
    let mut child = grouped(group.as_ref(), cores, app, work)
        .arg(&file)
        .args(["--control", "0", "--control-file"])
        .arg(&control)
        .env("DISPLAY", &screen.display)
        .env("HOME", work)
        .env("XDG_CONFIG_HOME", work)
        .env("XDG_CACHE_HOME", work)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(to)
        .spawn()
        .map_err(|e| format!("sh: {e}"))?;
    let measure = json!({"table": shape.get("table"), "name": "Une de plus", "expression": "1"}).to_string();
    let shot = work.join("window.png").display().to_string();
    // (the second page: the first has no visual)
    let page = json!({"page": 1}).to_string();
    let steps: [&[&str]; 8] = [
        &["ui.wait"],
        &["ui.set", &page],
        &["ui.wait"],
        &["command", "measure.add", &measure],
        &["command", "file.save"],
        &["ui.wait"],
        &["command", "edit.undo"],
        &["ui.screenshot", "--out", &shot],
    ];
    let mut said = String::new();
    while !control.exists() && t.elapsed() < PATIENCE && child.try_wait().is_ok_and(|s| s.is_none()) {
        std::thread::sleep(Duration::from_millis(50));
    }
    for step in steps {
        let made = Command::new(bin)
            .args(["ui", "--control"])
            .arg(&control)
            .args(step)
            .output()
            .map_err(|e| format!("{}: {e}", bin.display()))?;
        if !made.status.success() {
            let why = String::from_utf8_lossy(&made.stderr).replace(['\n', '|'], " ");
            said = format!("{}: {why}", step.join(" "));
            break;
        }
    }
    let seconds = t.elapsed().as_secs_f64();
    // (the app starts another of itself when it has to: both are there)
    let all = group.as_ref().map_or_else(|| vec![child.id()], Group::processes);
    let peak = all.into_iter().filter_map(peak_rss).reduce(u64::saturating_add);
    let ended = child.try_wait().map_err(|e| e.to_string())?.is_some();
    let killed = ended || group.as_ref().is_some_and(|g| g.kills() > 0);
    let _ = child.kill();
    let _ = child.wait();
    Ok(Outcome {
        verdict: match (killed, said.is_empty()) {
            (true, _) => "KILLED",
            (_, true) => "ok",
            _ => "refused",
        },
        seconds,
        peak,
        said,
    })
}

/// `bin` on `cores` cores in `group`, its large temporary files in `work`.
fn grouped(group: Option<&Group>, cores: u64, bin: &Path, work: &Path) -> Command {
    // the shell enters the group, then becomes the program: its memory is counted from the start
    let procs = group.map_or("/dev/null".into(), |g| {
        g.dir.join("cgroup.procs").display().to_string()
    });
    let mut c = Command::new("sh");
    c.args(["-c", "echo $$ > \"$0\" && exec taskset -c \"$@\"", &procs])
        .arg(format!("0-{}", cores.saturating_sub(1)))
        .arg(bin)
        .env("BICRAFT_AGG_CACHE", "0")
        .env("BICRAFT_SPILL_DIR", work);
    c
}

fn in_group(
    bin: &Path,
    args: &[String],
    work: &Path,
    limit: Option<u64>,
    cores: u64,
) -> Result<Outcome, String> {
    let group = limit.map(Group::new).transpose()?;
    let (out, err) = (work.join("stdout"), work.join("stderr"));
    let create = |p: &Path| std::fs::File::create(p).map_err(|e| format!("{}: {e}", p.display()));
    let t = Instant::now();
    let mut child = grouped(group.as_ref(), cores, bin, work)
        .args(args)
        .stdin(Stdio::null())
        .stdout(create(&out)?)
        .stderr(create(&err)?)
        .spawn()
        .map_err(|e| format!("sh: {e}"))?;
    let mut peak = None;
    let status = loop {
        // the peak only grows: the last one read is the process' own, up to 5 ms before its end
        peak = peak_rss(child.id()).or(peak);
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let seconds = t.elapsed().as_secs_f64();
    let text = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let killed = status.signal().is_some() || group.as_ref().is_some_and(|g| g.kills() > 0);
    let verdict = match (killed, status.success()) {
        (true, _) => "KILLED",
        (_, true) => "ok",
        _ => "refused",
    };
    let said = if verdict == "ok" {
        String::new()
    } else {
        let all = text(&err) + &text(&out);
        let line = all
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace('|', "/");
        line.chars()
            .rev()
            .take(400)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    };
    Ok(Outcome {
        verdict,
        seconds,
        peak,
        said,
    })
}
