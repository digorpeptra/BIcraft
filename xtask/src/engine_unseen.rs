//! `cargo xtask engine-bench unseen`: the DAX evaluator on data nobody tuned it for
//! (docs/dev/benches.md, "Data nobody tuned for").
//!
//! The engine bench has one sales star, and most of the engine's fast paths were written while
//! looking at it. Here a seed draws seventeen other models ([`models`]) and what the visuals of a
//! report ask of them ([`asks`]). Every query runs beside its like: the same kind of question,
//! over about as many groups, on the sales star of the same size. A query that costs several
//! times its like for each row read shows an edge of a fast path.
//!
//! - `run`: writes each model's files, builds it with `bicraft-cli run`, times its queries and
//!   their likes through `bicraft-cli mcp`, and keeps one JSON file per model; it goes on where a
//!   stopped run ended;
//! - `report`: the tables of a run, the largest losses first;
//! - `answers`: the same queries on smaller data against the general evaluator, which only the
//!   engine's own tests reach (`preview_eval_unseen_tests.rs`).
//!
//! The seeds the engine is worked on with ([`DEVELOPMENT_SEEDS`]) never judge it: without
//! `--seed`, `run` and `answers` draw a new one and print it.
//!
//! Role: measure query (cli)

#[path = "engine_unseen/asks.rs"]
pub mod asks;
#[path = "engine_unseen/compose.rs"]
pub mod compose;
#[path = "engine_unseen/forms.rs"]
pub mod forms;
#[path = "engine_unseen/ground.rs"]
pub mod ground;
#[path = "engine_unseen/mixed.rs"]
pub mod mixed;
#[path = "engine_unseen/models.rs"]
pub mod models;
#[path = "engine_unseen/profile.rs"]
mod profile;
#[path = "engine_unseen/sql.rs"]
pub mod sql;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use serde_json::{Value, json};

use crate::engine_bench::{Mcp, eval_params, median, num, opt, read_json, str_of, write};
use asks::{Crossed, Days, Field, Num, Other, Reach, Tree, View};
use models::{KINDS, Model};

const USAGE: &str = "\
usage: cargo xtask engine-bench unseen <step> ARGS   (docs/dev/benches.md, Data nobody tuned for)
  models [--seed S] [--rows N] [--questions composed]
                                              what the seed draws: tables, traits and queries, or the
                                              questions composed at random over them, with a text of SQL
  gen --kind K --out DIR [--seed S] [--rows N]
                                              one model's files, build.json and queries.json
  run --bin EXE --work DIR [--seed S] [--rows 1000000,10000000] [--threads 4,1] [--reps 5]
      [--only K1,K2] [--timeout-ms 30000] [--keep] [--questions composed]
                                              times every model, one JSON file each under
                                              DIR/<rows>; goes on where it stopped, so each build
                                              of the engine needs a DIR of its own
  file --pbix FILE --name NAME --bin EXE --work DIR [--seed S] [--threads 4,1] [--reps 5]
      [--timeout-ms 30000]
                                              the same over a file somebody else made, beside a
                                              star of as many rows (DIR then holds names and
                                              values of the file)
  report --work DIR [--over 3] [--markdown FILE]
                                              each query beside its like on the sales star, the
                                              largest losses first (--over 0: every query)
  answers [--seed S] [--rows 4000] [--models 17] [--seconds T] [--release] [--questions composed]
                                              every answer against the general evaluator, and the
                                              blank members against the rows (the engine's tests;
                                              T: longest for one reference answer)
--questions composed: questions put together from pieces (oracles/open-bench/COMPOSED.md), whose like on the
star is the plain sum by as many groups; without it, the drawn forms.
Development seeds: DEVELOPMENT_SEEDS of engine_unseen.rs. Without --seed, `run` and `answers` draw a new one and print it.
";

/// The seeds to look at while working on the engine (the last one judged it once). Any other one may
/// judge it.
pub const DEVELOPMENT_SEEDS: [u64; 102] = [
    1, 2, 3, 151_385, 317_678, 274_684, 330_565, 641_903, 660_947, 811_478, 905_317, 118_246, 701_925,
    113_828, 512_207, 738_451, 240_621, 879_968, 345_927, 633_465, 186_236, 319_122, 548_650, 364_044,
    346_234, 328_104, 338_753, 111_922, 195_618, 225_387, 391_180, 548_402, 911_849, 730_914, 288_467,
    777_123, 630_599, 298_291, 180_629, 797_632, 905_113, 460_277, 112_177, 393_848, 205_735, 4_417, 9_053,
    180_561, 822_911, 846_372, 296_844, 539_795, 728_249, 433_327, 260_302, 640_381, 989_037, 377_379,
    118_882, 996_507, 216_775, 866_712, 452_980, 72_275, 530_017, 111_600, 181_249, 173_792, 195_376,
    609_665, 635_897, 682_947, 109_883, 970_794, 8_643, 760_894, 745_118, 542_212, 352_315, 596_664, 664_147,
    152_594, 255_044, 709_909, 520_416, 679_332, 220_754, 363_231, 982_731, 473_991, 32_712, 798_987,
    121_798, 459_516, 602_679, 803_545, 711_820, 35_627, 418_231, 185_183, 143_501, 110_939,
];

/// Seconds after which a query is not run again, cold or warm.
const ENOUGH: f64 = 12.0;

/// Rows of the models when the caller does not say.
const ROWS: u64 = 1_000_000;

pub fn cmd(args: &[String]) -> Result<(), String> {
    let a: Vec<&str> = args.iter().map(String::as_str).collect();
    let seed = num(&a, "--seed")?;
    match a.first().copied() {
        Some("models") => {
            let seed = seed.unwrap_or_else(new_seed);
            let composed = composed(&a)?;
            print!("{}", listing(seed, num(&a, "--rows")?.unwrap_or(ROWS), composed));
            Ok(())
        }
        Some("gen") => {
            let kind = opt(&a, "--kind").ok_or("gen: --kind is required")?;
            let out = Path::new(opt(&a, "--out").ok_or("gen: --out is required")?);
            let seed = seed.unwrap_or_else(new_seed);
            let rows = num(&a, "--rows")?.unwrap_or(ROWS);
            let m = models::model(kind, seed, rows).ok_or_else(|| unknown(kind))?;
            files(&m, out, seed, rows)?;
            eprintln!(
                "{kind}, seed {seed}; next: bicraft-cli run --file {}",
                out.join("build.json").display()
            );
            Ok(())
        }
        Some("run") => run(&Plan::of(&a, seed.unwrap_or_else(new_seed))?),
        Some("file") => {
            let pbix = opt(&a, "--pbix").ok_or("file: --pbix is required")?;
            let name = opt(&a, "--name").ok_or("file: --name is required")?;
            one_file(
                &Plan::of(&a, seed.unwrap_or_else(new_seed))?,
                Path::new(pbix),
                name,
            )
        }
        Some("report") => {
            let work = opt(&a, "--work").ok_or("report: --work is required")?;
            let over = num(&a, "--over")?.unwrap_or(3);
            let md = report(Path::new(work), over as f64)?;
            print!("{md}");
            opt(&a, "--markdown").map_or(Ok(()), |f| write(Path::new(f), &md))
        }
        Some("answers") => answers(&a, seed.unwrap_or_else(new_seed)),
        _ => Err(USAGE.to_string()),
    }
}

/// Whether `--questions composed` asks for the composed questions.
fn composed(a: &[&str]) -> Result<bool, String> {
    match opt(a, "--questions") {
        None => Ok(false),
        Some("composed") => Ok(true),
        Some(other) => Err(format!(
            "--questions {other}: composed, or nothing for the drawn forms"
        )),
    }
}

fn unknown(kind: &str) -> String {
    format!("unknown kind of model `{kind}` ({})", KINDS.join(", "))
}

/// A seed no development run used.
fn new_seed() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seed = models::mix(u64::try_from(now & u128::from(u64::MAX)).unwrap_or(0)) % 1_000_000;
    let seed = if DEVELOPMENT_SEEDS.contains(&seed) {
        seed + 1_000_000
    } else {
        seed
    };
    eprintln!("seed {seed}");
    seed
}

// ---------------------------------------------------------------------------------------------
// queries
// ---------------------------------------------------------------------------------------------

/// The sales star of `cargo xtask engine-bench gen --rows N` as the queries see it.
fn star(rows: u64) -> View {
    let quarters = |n: u64, of: &dyn Fn(u64) -> String| -> Vec<String> {
        let mut all: Vec<String> = (0..9).map(|i| of(1 + (n - 1) * i / 8)).collect();
        all.dedup();
        all
    };
    let field = |name: &str, reach: Reach, distinct: u64, of: &dyn Fn(u64) -> String, piece: &str| Field {
        name: name.into(),
        distinct,
        reach,
        samples: quarters(distinct, of),
        ordered: piece.is_empty(),
        piece: Some(piece.to_string()).filter(|p| !p.is_empty()),
        blanks: false,
        unique: false,
    };
    let days = crate::engine_bench::calendar_days() as u64;
    let day = |k: u64| {
        let (y, m, d) = crate::engine_bench::ymd(k as i64 - 1);
        format!("DATE({y}, {m}, {d})")
    };
    let month = |k: u64| (202_101 + (k - 1) / 12 * 100 + (k - 1) % 12).to_string();
    let plain = |k: u64| k.to_string();
    let customers = crate::engine_bench::default_customers(rows);
    let (near, fact) = (Reach::Near, Reach::Fact);
    let name = |s: &'static str, w: usize| move |k: u64| format!("\"{s}{k:0w$}\"");
    let date = field("'Calendrier'[Date]", near, days, &day, "");
    let year = field("'Calendrier'[Annee]", near, 5, &|k| (2020 + k).to_string(), "");
    let by_month = field("'Calendrier'[AnneeMois]", near, 60, &month, "");
    let category = field("'Produit'[Categorie]", near, 10, &name("Cat", 2), "3");
    let customer = field("'Ventes'[ClientKey]", fact, customers, &plain, "");
    let product = field("'Ventes'[ProduitKey]", fact, 1_000, &plain, "");
    let store = field("'Ventes'[MagasinKey]", fact, 200, &plain, "");
    let by = vec![
        category.clone(),
        field("'Produit'[SousCategorie]", near, 50, &name("Sous", 2), "3"),
        field("'Produit'[Produit]", near, 1_000, &name("P", 4), "3"),
        field("'Magasin'[Region]", near, 8, &name("Region", 1), "3"),
        field("'Magasin'[Magasin]", near, 200, &name("M", 3), "3"),
        year.clone(),
        by_month.clone(),
        date.clone(),
        field("'Ventes'[Quantite]", fact, 10, &plain, ""),
        field("'Ventes'[Date]", fact, days, &day, ""),
        customer.clone(),
        product.clone(),
        store.clone(),
    ];
    let measure = |column: &str, name: &str, middle: &str, high: &str| Num {
        column: format!("'Ventes'[{column}]"),
        measure: Some(format!("[{name}]")),
        middle: middle.into(),
        high: high.into(),
        real: false,
    };
    View {
        fact: "'Ventes'".into(),
        rows,
        other: Some(Other {
            sum: "[Qte]".into(),
            rows: 0,
            shared: (0..by.len()).collect(),
        }),
        crossed: Some(Crossed {
            count: format!("DISTINCTCOUNT({})", store.name),
            by: category,
        }),
        tree: Some(Tree {
            table: "'Produit'".into(),
            condition: "SEARCH(\"12\", 'Produit'[Produit], 1, 0) >= 1".into(),
            member: 0,
        }),
        by,
        area: Some((customer.clone(), product.clone())),
        roles: Vec::new(),
        ids: vec![customer, product, store],
        nums: vec![
            measure("Montant", "CA", "1000", "1990"),
            measure("Quantite", "Qte", "5", "10"),
        ],
        prices: vec!["'Produit'[PrixCatalogue]".into()],
        days: Some(Days {
            week: Field::default(),
            date,
            year,
            month: by_month,
            inactive: Vec::new(),
        }),
    }
}

/// The queries over the `views` of the model `name` as the bench runs them: DAX, its like on the
/// star, the rows it reads.
fn listed(name: &str, views: &[View], seed: u64, star: &View) -> Vec<Value> {
    let drawn = asks::queries(name, views, seed);
    let written = drawn.iter().enumerate().filter_map(|(i, (at, a))| {
        let v = views.get(*at)?;
        let like = asks::like(a, v, star);
        Some(json!({
            "id": format!("{name} {:02}", i + 1),
            "kind": a.kind.title(),
            "dax": asks::text(a, v),
            "rows_read": asks::rows_read(a, v),
            "like": asks::text(&like, star),
        }))
    });
    written.collect()
}

/// The composed questions of a model as the bench runs them. Their like on the star is the plain sum by a column of
/// about as many values as the first key: what the pieces cost beside the scan they cannot do without.
fn composed_over(m: &Model, seed: u64, star: &View) -> Vec<Value> {
    let (Ok(g), Some(v)) = (ground::ground(m), m.views.first()) else {
        return Vec::new();
    };
    let drawn = compose::draw(m.kind, &g, seed, compose::QUESTIONS);
    let written = drawn.iter().enumerate().filter_map(|(i, q)| {
        let first = q.keys.first().and_then(|k| g.col(k.column()).ok());
        let by = first.and_then(|c| v.by.iter().position(|f| f.name == c.dax));
        let plain = asks::Ask {
            by: by.into_iter().collect(),
            ..asks::ask(&mut models::Rng::of(0, "like"), v, asks::Kind::By1)
        };
        Some(json!({
            "id": format!("{} C{:02}", m.kind, i + 1),
            "kind": compose::pieces(q, &g).join("; "),
            "dax": compose::text(q, &g).ok()?,
            "rows_read": g.rows,
            "like": asks::text(&asks::like(&plain, v, star), star),
            "sql": sql::composed::texts(q, &g, sql::Dialect::DuckDb).ok()?.all,
        }))
    });
    written.collect()
}

/// The queries of a model: the composed ones, or those of the drawn forms.
fn asked_of(m: &Model, seed: u64, star: &View, composed: bool) -> Vec<Value> {
    if composed {
        composed_over(m, seed, star)
    } else {
        listed(m.kind, &m.views, seed, star)
    }
}

fn listing(seed: u64, rows: u64, composed: bool) -> String {
    let mut out = format!("seed {seed}, {rows} rows\n");
    let star = star(rows);
    for m in KINDS.iter().filter_map(|k| models::model(k, seed, rows)) {
        let _ = writeln!(out, "\n{}: {}", m.kind, m.traits);
        for t in &m.tables {
            let _ = writeln!(out, "  {} rows, {} columns: {}", t.rows, t.columns.len(), t.name);
        }
        for q in asked_of(&m, seed, &star, composed) {
            let _ = writeln!(
                out,
                "  {} ({})\n      {}\n      {}",
                str_of(&q, "id"),
                str_of(&q, "kind"),
                str_of(&q, "dax"),
                q["sql"][0].as_str().unwrap_or(str_of(&q, "like"))
            );
        }
    }
    out
}

/// A model's CSV files, `build.json` and `queries.json` in `out`.
fn files(m: &Model, out: &Path, seed: u64, rows: u64) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let out = crate::engine_bench::plain_dir(out)?;
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    models::write_csv(m, &out, threads)?;
    let build = Value::Array(models::build_commands(m, &out, &out.join("bench.pbix")));
    write(&out.join("build.json"), &build.to_string())?;
    // what the other engines read of it (`oracles/open-bench/page.py`)
    write(&out.join("tables.json"), &sql::tables(m).to_string())?;
    let queries = Value::Array(listed(m.kind, &m.views, seed, &star(rows)));
    let text = serde_json::to_string_pretty(&queries).map_err(|e| e.to_string())?;
    write(&out.join("queries.json"), &text)
}

// ---------------------------------------------------------------------------------------------
// the run
// ---------------------------------------------------------------------------------------------

struct Plan {
    bin: PathBuf,
    work: PathBuf,
    seed: u64,
    rows: Vec<u64>,
    threads: Vec<u64>,
    reps: u64,
    only: Vec<String>,
    timeout: u64,
    keep: bool,
    composed: bool,
}

impl Plan {
    fn of(a: &[&str], seed: u64) -> Result<Plan, String> {
        let list = |name: &str, default: &[u64]| -> Result<Vec<u64>, String> {
            let Some(text) = opt(a, name) else {
                return Ok(default.to_vec());
            };
            let each = text.split(',').map(|n| n.replace('_', "").parse());
            each.collect::<Result<_, _>>()
                .map_err(|e| format!("{name} {text}: {e}"))
        };
        let only: Vec<String> = opt(a, "--only")
            .map(|s| s.split(',').map(str::to_string).collect())
            .unwrap_or_default();
        if let Some(k) = only.iter().find(|k| !KINDS.contains(&k.as_str())) {
            return Err(unknown(k));
        }
        Ok(Plan {
            bin: opt(a, "--bin").ok_or("run: --bin is required")?.into(),
            work: opt(a, "--work").ok_or("run: --work is required")?.into(),
            seed,
            rows: list("--rows", &[ROWS, 10 * ROWS])?,
            threads: list("--threads", &[4, 1])?,
            reps: num(a, "--reps")?.unwrap_or(5).max(1),
            only,
            timeout: num(a, "--timeout-ms")?.unwrap_or(30_000),
            keep: a.contains(&"--keep"),
            composed: composed(a)?,
        })
    }
}

/// Builds `dir/bench.pbix` from `dir/build.json` and removes the CSV files; the seconds it took.
pub(crate) fn build(bin: &Path, dir: &Path) -> Result<f64, String> {
    let start = Instant::now();
    let out = Command::new(bin)
        .args(["run", "--file"])
        .arg(dir.join("build.json"))
        .output()
        .map_err(|e| format!("{}: {e}", bin.display()))?;
    if !out.status.success() {
        let said = |b: &[u8]| String::from_utf8_lossy(b).chars().take(2_000).collect::<String>();
        return Err(format!(
            "{}: {}\n{}{}",
            dir.display(),
            out.status,
            said(&out.stdout),
            said(&out.stderr)
        ));
    }
    let took = start.elapsed().as_secs_f64();
    drop_csv(dir)?;
    Ok(took)
}

/// Removes a model's CSV files: what was made from them stays.
pub(crate) fn drop_csv(dir: &Path) -> Result<(), String> {
    for f in std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten() {
        if f.path().extension().is_some_and(|e| e == "csv") {
            std::fs::remove_file(f.path()).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn run(plan: &Plan) -> Result<(), String> {
    eprintln!("seed {}", plan.seed);
    for &rows in &plan.rows {
        let out = tier(plan, rows)?;
        for kind in KINDS {
            if !plan.only.is_empty() && !plan.only.iter().any(|k| k == kind) {
                continue;
            }
            let file = out.join(format!("{kind}-{}.json", plan.seed));
            let m = models::model(kind, plan.seed, rows).ok_or_else(|| unknown(kind))?;
            // what an earlier run timed is kept: only the other queries are run
            let earlier = read_json(&file).ok();
            let timed = |q: &Value| {
                let known = earlier
                    .as_ref()
                    .and_then(|m| m.get("queries"))
                    .and_then(Value::as_array);
                known.is_some_and(|all| all.iter().any(|k| k.get("dax") == q.get("dax")))
            };
            let mut asked = asked_of(&m, plan.seed, &star(rows), plan.composed);
            asked.retain(|q| !timed(q));
            if asked.is_empty() {
                continue;
            }
            let dir = plan.work.join(format!("data-{kind}-{}-{rows}", plan.seed));
            let pbix = dir.join("bench.pbix");
            let mut build_s = None;
            if !pbix.is_file() {
                files(&m, &dir, plan.seed, rows)?;
                build_s = Some(build(&plan.bin, &dir)?);
            }
            let start = Instant::now();
            let mut measured = measure(plan, rows, asked, &pbix)?;
            measured["kind"] = json!(kind);
            measured["traits"] = json!(m.traits);
            measured["build_s"] = json!(build_s);
            if let Some(mut m) = earlier {
                if let (Some(all), Some(new)) = (
                    m.get_mut("queries").and_then(Value::as_array_mut),
                    measured.get_mut("queries").and_then(Value::as_array_mut),
                ) {
                    all.append(new);
                }
                measured = m;
            }
            let text = serde_json::to_string_pretty(&measured).map_err(|e| e.to_string())?;
            write(&file, &text)?;
            if !plan.keep {
                std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            eprintln!(
                "{kind}, {rows} rows: built in {:.0} s, measured in {:.0} s",
                build_s.unwrap_or(0.0),
                start.elapsed().as_secs_f64()
            );
        }
    }
    Ok(())
}

/// The folder of the measures over `rows` rows, the star of that size built beside it.
fn tier(plan: &Plan, rows: u64) -> Result<PathBuf, String> {
    let out = plan.work.join(rows.to_string());
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    let star = plan.work.join(format!("star-{rows}"));
    if !star.join("bench.pbix").is_file() {
        crate::engine_bench::generate(&star, rows, crate::engine_bench::default_customers(rows))?;
        let took = build(&plan.bin, &star)?;
        eprintln!("star, {rows} rows: built in {took:.0} s");
    }
    Ok(out)
}

/// Draws queries over the file `pbix` and times them beside a star of as many rows as its largest
/// table of facts.
fn one_file(plan: &Plan, pbix: &Path, name: &str) -> Result<(), String> {
    let mut s = Mcp::start_with(&plan.bin, false, &[])?;
    let (_, opened) = s.command("file.open", json!({"path": pbix.display().to_string()}))?;
    opened.map_err(|e| format!("file.open: {e}"))?;
    let views = profile::views(&mut s)?;
    s.close();
    let rows = views.iter().map(|v| v.rows).max().unwrap_or(0);
    if rows == 0 {
        return Err(format!("{}: no rows", pbix.display()));
    }
    let out = tier(plan, rows)?;
    let asked = listed(name, &views, plan.seed, &star(rows));
    let mut measured = measure(plan, rows, asked, pbix)?;
    measured["kind"] = json!(name);
    let text = serde_json::to_string_pretty(&measured).map_err(|e| e.to_string())?;
    write(&out.join(format!("{name}-{}.json", plan.seed)), &text)
}

/// Times the queries `asked` of `pbix`, and those of their likes on the star of `rows` rows that
/// no other model asked.
fn measure(plan: &Plan, rows: u64, mut asked: Vec<Value>, pbix: &Path) -> Result<Value, String> {
    let star_file = plan.work.join(format!("star-{rows}")).join("bench.pbix");
    let likes_file = plan.work.join(rows.to_string()).join("star.json");
    let mut likes = read_json(&likes_file).unwrap_or_else(|_| json!({}));
    let mut peak = 0;
    for &threads in &plan.threads {
        let key = threads.to_string();
        // (one that ran out of time already is not run again on fewer threads)
        let over = |q: &Value| {
            let runs = q.get("runs").and_then(Value::as_object);
            let mut runs = runs.into_iter().flat_map(|r| r.values());
            runs.find(|t| t.get("over_s").is_some_and(Value::is_number))
                .cloned()
        };
        let left: Vec<usize> = (0..asked.len())
            .filter(|i| asked.get(*i).is_some_and(|q| over(q).is_none()))
            .collect();
        let texts: Vec<&str> = left
            .iter()
            .filter_map(|i| Some(str_of(asked.get(*i)?, "dax")))
            .collect();
        let (times, memory) = timed(plan, pbix, &texts, threads)?;
        peak = peak.max(memory);
        // the likes nobody asked yet, each once
        let mut new: Vec<&str> = asked
            .iter()
            .map(|q| str_of(q, "like"))
            .filter(|q| likes.pointer(&format!("/{}/{key}", pointer(q))).is_none())
            .collect();
        new.sort_unstable();
        new.dedup();
        let (star_times, _) = timed(plan, &star_file, &new, threads)?;
        for (q, t) in new.iter().zip(star_times) {
            likes[*q][&key] = t;
        }
        let mut times = times.into_iter();
        for (i, q) in asked.iter_mut().enumerate() {
            let t = if left.contains(&i) { times.next() } else { over(q) };
            q["runs"][&key] = t.unwrap_or(Value::Null);
        }
    }
    for q in &mut asked {
        q["like_runs"] = likes[str_of(q, "like")].clone();
        q["like_rows"] = json!(rows);
    }
    write(&likes_file, &likes.to_string())?;
    Ok(json!({
        "seed": plan.seed,
        "rows": rows,
        "bytes": std::fs::metadata(pbix).map_or(0, |f| f.len()),
        "peak_memory": peak,
        "queries": asked,
    }))
}

/// A key as a JSON pointer writes it.
fn pointer(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// Each query in one session of `bicraft-cli mcp` on `threads` threads: run once to load its
/// columns, then `reps` times with every kept result forgotten (cold) and as many without
/// (warm), then once more with the engine's trace. Also the session's peak memory.
fn timed(plan: &Plan, pbix: &Path, queries: &[&str], threads: u64) -> Result<(Vec<Value>, u64), String> {
    if queries.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let env = [("BICRAFT_SCAN_THREADS", threads.to_string())];
    let open = || -> Result<Mcp, String> {
        let mut s = Mcp::start_with(&plan.bin, false, &env)?;
        let (_, opened) = s.command("file.open", json!({"path": pbix.display().to_string()}))?;
        opened.map_err(|e| format!("file.open: {e}"))?;
        Ok(s)
    };
    let mut s = open()?;
    let mut all = Vec::with_capacity(queries.len());
    let mut peak = 0;
    for q in queries {
        let one = one_query(&mut s, q, plan);
        let one = match one {
            Ok(v) => v,
            // the process ended: the others still have their turn
            Err(e) => {
                s = open()?;
                json!({"error": format!("the engine stopped: {e}")})
            }
        };
        peak = peak.max(memory(&s));
        all.push(one);
    }
    s.close();
    Ok((all, peak))
}

fn memory(s: &Mcp) -> u64 {
    let all = s.peak_memory();
    all.get("peak_working_set").and_then(Value::as_u64).unwrap_or(0)
}

fn one_query(s: &mut Mcp, q: &str, plan: &Plan) -> Result<Value, String> {
    let ask = || eval_params(q, plan.timeout);
    let stopped = |r: &Result<Value, String>| matches!(r, Err(e) if e.contains("more than its budget"));
    let (first, mut answer) = s.command("dax.evaluate", ask())?;
    let mut last = first;
    if stopped(&answer) {
        // its columns are read now: the time allowed is for the query alone
        (last, answer) = s.command("dax.evaluate", ask())?;
    }
    let over = stopped(&answer).then_some(last);
    let answer = match answer {
        Ok(v) => fingerprint(&v),
        Err(e) => {
            let said: String = e.chars().take(300).collect();
            return Ok(json!({"first_s": first, "over_s": over, "error": said}));
        }
    };
    // `reps` runs, fewer when they take long: a query of several seconds says enough. The first run is
    // not one of them: it reads the columns from the file, for a large dimension the longest part
    let mut unlike = false;
    let mut times = |s: &mut Mcp, cold: bool| -> Result<Vec<f64>, String> {
        let mut all: Vec<f64> = Vec::new();
        for _ in 0..plan.reps {
            if all.iter().sum::<f64>() > ENOUGH {
                break;
            }
            if cold {
                s.command("dax.clear_cache", json!({}))?.1?;
            }
            let (t, r) = s.command("dax.evaluate", ask())?;
            all.push(t);
            unlike |= r.map(|v| fingerprint(&v)).as_ref() != Ok(&answer);
        }
        Ok(all)
    };
    let cold = times(s, true)?;
    let warm = times(s, false)?;
    s.command("dax.clear_cache", json!({}))?.1?;
    let mut detailed = ask();
    detailed["detail"] = json!(true);
    let trace = s.command("dax.evaluate", detailed)?.1.ok();
    let path = trace
        .as_ref()
        .and_then(|v| v.get("detail"))
        .map(path_of)
        .unwrap_or_default();
    Ok(json!({
        "first_s": first, "cold_s": median(&cold), "cold_runs_s": cold,
        "warm_s": median(&warm), "warm_runs_s": warm,
        "answer": answer, "unlike": unlike, "path": path,
    }))
}

/// The rows of an answer in few letters: the same answer gives the same ones.
fn fingerprint(answer: &Value) -> String {
    let text = answer.get("results").map(Value::to_string).unwrap_or_default();
    let h = text.bytes().fold(0, |h, b| models::mix(h ^ u64::from(b)));
    format!("{h:016x}")
}

/// Which way a query took, from the engine's trace: its requests to the column store by kind,
/// those the store declined, the rows they scanned, and the time left to the evaluator.
pub(crate) fn path_of(detail: &Value) -> Value {
    let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
    let mut declined: BTreeMap<String, u64> = BTreeMap::new();
    let empty = Vec::new();
    for r in detail.get("requests").and_then(Value::as_array).unwrap_or(&empty) {
        if r.get("level").and_then(Value::as_u64) != Some(0) {
            continue;
        }
        let name = format!("{} {}", str_of(r, "kind"), str_of(r, "function"));
        let into = if r.get("answered") == Some(&Value::Bool(false)) {
            &mut declined
        } else {
            &mut kinds
        };
        *into.entry(name.trim().to_string()).or_default() += 1;
    }
    let said = |of: &BTreeMap<String, u64>| {
        let all: Vec<String> = of.iter().map(|(k, n)| format!("{k} ×{n}")).collect();
        all.join(", ")
    };
    json!({
        "requests": said(&kinds),
        "declined": said(&declined),
        "dropped": detail.get("requests_dropped"),
        "rows_scanned": detail.get("rows_scanned"),
        "rows_materialized": detail.get("rows_materialized"),
        "total_ms": detail.get("total_ms"),
        "evaluation_ms": detail.get("evaluation_ms"),
    })
}

// ---------------------------------------------------------------------------------------------
// the report
// ---------------------------------------------------------------------------------------------

/// A timed query beside its like.
struct Line {
    id: String,
    kind: String,
    rows: u64,
    threads: String,
    cold: f64,
    /// Not for a query stopped at the time allowed.
    warm: Option<f64>,
    /// Nanoseconds for each row of facts read, cold: here and on the star.
    row: f64,
    like_row: f64,
    /// Seconds more than the like would take over as many rows.
    lost: f64,
    path: String,
}

impl Line {
    fn factor(&self) -> f64 {
        self.row / self.like_row
    }
}

fn seconds(s: f64) -> String {
    if s < 1.0 {
        format!("{:.1} ms", s * 1000.0)
    } else {
        format!("{s:.2} s")
    }
}

/// Fixed costs weigh on a few rows: less than this lost is no finding, in seconds.
const LEAST_LOST: f64 = 0.002;

/// Nanoseconds for each row past which a query is slow whatever its like takes.
const SLOW: f64 = 100.0;

/// The runs of a query on both data sets, by number of threads; its errors go to `notes`.
fn lines(m: &Value, q: &Value, notes: &mut Vec<String>) -> Vec<Line> {
    let mut all = Vec::new();
    let rows = m.get("rows").and_then(Value::as_u64).unwrap_or(1);
    let empty = serde_json::Map::new();
    let runs = q.get("runs").and_then(Value::as_object).unwrap_or(&empty);
    let mut answers: Vec<&str> = Vec::new();
    for (threads, t) in runs {
        let id = str_of(q, "id");
        let at = format!("{id}, {rows} rows, {threads} threads");
        let time = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64);
        let over = time(t, "over_s");
        if let Some(e) = t.get("error").and_then(Value::as_str).filter(|_| over.is_none()) {
            notes.push(format!("{at}: {e}\n  {}", str_of(q, "dax")));
            continue;
        }
        if t.get("unlike") == Some(&Value::Bool(true)) {
            notes.push(format!("{at}: not the same answer cold and warm"));
        }
        if over.is_none() {
            answers.push(str_of(t, "answer"));
        }
        let like = q.get("like_runs").and_then(|l| l.get(threads));
        let Some(cold) = over.or(time(t, "cold_s")) else {
            continue;
        };
        let Some(like) = like.and_then(|l| time(l, "cold_s").or(time(l, "over_s"))) else {
            notes.push(format!("{at}: its like gave no time\n  {}", str_of(q, "like")));
            continue;
        };
        let per = |k: &str| q.get(k).and_then(Value::as_f64).unwrap_or(1.0).max(1.0);
        let (read, like_read) = (per("rows_read"), per("like_rows"));
        let path = t.get("path").cloned().unwrap_or_default();
        let ms = |k: &str| path.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let mut way = str_of(&path, "requests").to_string();
        if !str_of(&path, "declined").is_empty() {
            let _ = write!(way, "; declined {}", str_of(&path, "declined"));
        }
        let _ = write!(
            way,
            "; {:.0} % outside the store; {:.1} × the rows",
            100.0 * ms("evaluation_ms") / ms("total_ms").max(0.001),
            ms("rows_scanned") / read
        );
        if over.is_some() {
            way = "stopped at the time allowed".into();
        }
        all.push(Line {
            id: id.into(),
            kind: str_of(q, "kind").into(),
            rows,
            threads: threads.clone(),
            cold,
            warm: time(t, "warm_s"),
            row: cold * 1e9 / read,
            like_row: like * 1e9 / like_read,
            lost: cold - like * read / like_read,
            path: way,
        });
    }
    answers.sort_unstable();
    answers.dedup();
    if answers.len() > 1 {
        notes.push(format!(
            "{}, {rows} rows: the answer changes with the number of threads",
            str_of(q, "id")
        ));
    }
    all
}

/// The files of a run: one of each model, by its rows.
fn measured(work: &Path) -> Result<Vec<Value>, String> {
    let mut all = Vec::new();
    let list = |d: &Path| -> Result<Vec<PathBuf>, String> {
        let read = std::fs::read_dir(d).map_err(|e| format!("{}: {e}", d.display()))?;
        let mut v: Vec<PathBuf> = read.flatten().map(|e| e.path()).collect();
        v.sort();
        Ok(v)
    };
    for dir in list(work)? {
        let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.parse::<u64>().is_err() {
            continue;
        }
        for f in list(&dir)? {
            let json = f.extension().is_some_and(|e| e == "json");
            if json && f.file_stem().is_some_and(|n| n != "star") {
                all.push(read_json(&f)?);
            }
        }
    }
    all.sort_by_key(|m| m.get("rows").and_then(Value::as_u64));
    Ok(all)
}

fn report(work: &Path, over: f64) -> Result<String, String> {
    let models = measured(work)?;
    if models.is_empty() {
        return Err(format!("{}: no measured model", work.display()));
    }
    let mut notes = Vec::new();
    let mut all: Vec<Line> = Vec::new();
    let mut md = String::from(
        "| Model | Rows | Threads | Queries | Cold | Warm | ns a row | On the star | Times the star | Over |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n",
    );
    for m in &models {
        let empty = Vec::new();
        let queries = m.get("queries").and_then(Value::as_array).unwrap_or(&empty);
        let mut by: BTreeMap<String, Vec<Line>> = BTreeMap::new();
        for l in queries.iter().flat_map(|q| lines(m, q, &mut notes)) {
            by.entry(l.threads.clone()).or_default().push(l);
        }
        for (threads, ls) in by {
            let mid =
                |f: &dyn Fn(&Line) -> f64| median(&ls.iter().map(f).collect::<Vec<_>>()).unwrap_or(f64::NAN);
            let warm: Vec<f64> = ls.iter().filter_map(|l| l.warm).collect();
            let _ = writeln!(
                md,
                "| {} | {} | {threads} | {} | {} | {} | {:.2} | {:.2} | {:.1} | {} |",
                str_of(m, "kind"),
                m.get("rows").unwrap_or(&Value::Null),
                ls.len(),
                seconds(mid(&|l| l.cold)),
                seconds(median(&warm).unwrap_or(f64::NAN)),
                mid(&|l| l.row),
                mid(&|l| l.like_row),
                mid(&Line::factor),
                ls.iter()
                    .filter(|l| l.factor() > over && l.lost > LEAST_LOST)
                    .count(),
            );
            all.extend(ls);
        }
    }
    let _ = writeln!(
        md,
        "\nMedians of the model's queries; the last column counts those over {over} times their like.\n"
    );
    by_question(&mut md, &all);
    let (mut worse, mut both): (Vec<Line>, Vec<Line>) = all.into_iter().partition(|l| l.factor() > over);
    // (`--over 0` lists every query)
    worse.retain(|l| over <= 0.0 || l.lost > LEAST_LOST);
    worse.sort_by(|a, b| b.lost.total_cmp(&a.lost));
    listed_lines(&mut md, &worse);
    // (those only the star is slow at are here too: its own benchmark does not ask them)
    let slowest = |l: &Line| l.row.max(l.like_row);
    both.retain(|l| slowest(l) > SLOW);
    both.sort_by(|a, b| slowest(b).total_cmp(&slowest(a)));
    if !both.is_empty() {
        let _ = writeln!(
            md,
            "\nSlow on the star too, over {SLOW} ns for each row on either:\n"
        );
        listed_lines(&mut md, &both);
    }
    if !notes.is_empty() {
        let _ = writeln!(md, "\nNot timed or not the same:\n\n- {}", notes.join("\n- "));
    }
    Ok(md)
}

/// Each kind of question at each size, on the most threads timed: the median query, and the worst of
/// those that lose something.
fn by_question(md: &mut String, all: &[Line]) {
    let threads = |l: &Line| l.threads.parse::<u64>().unwrap_or(0);
    let most = all.iter().map(threads).max().unwrap_or(0);
    let mut kinds: BTreeMap<(u64, &str), Vec<&Line>> = BTreeMap::new();
    for l in all.iter().filter(|l| threads(l) == most) {
        // (a composed question counts under each of its pieces)
        for kind in l.kind.split("; ") {
            kinds.entry((l.rows, kind)).or_default().push(l);
        }
    }
    let _ = writeln!(
        md,
        "| Asks, {most} threads | Rows | Queries | ns a row | On the star | Times the star | Worst |\n|---|---:|---:|---:|---:|---:|---:|"
    );
    for ((rows, kind), ls) in kinds {
        let mid = |f: &dyn Fn(&Line) -> f64| {
            let all: Vec<f64> = ls.iter().map(|l| f(l)).collect();
            median(&all).unwrap_or(f64::NAN)
        };
        // (over a handful of rows a millisecond is many times the like: no finding)
        let lost = ls.iter().filter(|l| l.lost > LEAST_LOST);
        let worst = lost.map(|l| l.factor()).fold(1.0, f64::max);
        let _ = writeln!(
            md,
            "| {kind} | {rows} | {} | {:.2} | {:.2} | {:.1} | {worst:.1} |",
            ls.len(),
            mid(&|l| l.row),
            mid(&|l| l.like_row),
            mid(&Line::factor),
        );
    }
    let _ = writeln!(md);
}

fn listed_lines(md: &mut String, lines: &[Line]) {
    let _ = writeln!(
        md,
        "| Query | Asks | Rows | Threads | Cold | Warm | ns a row | On the star | Times | Lost | Way |\n|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|"
    );
    for l in lines {
        let _ = writeln!(
            md,
            "| {} | {} | {} | {} | {} | {} | {:.2} | {:.2} | {:.1} | {} | {} |",
            l.id,
            l.kind,
            l.rows,
            l.threads,
            seconds(l.cold),
            l.warm.map_or("–".into(), seconds),
            l.row,
            l.like_row,
            l.factor(),
            seconds(l.lost),
            l.path
        );
    }
}

// ---------------------------------------------------------------------------------------------
// the answers
// ---------------------------------------------------------------------------------------------

/// The engine's tests that compare every answer with the general evaluator's, and the blank members with
/// the rows of the files.
const ANSWERS: &str = "unseen_tests::unseen_";

fn answers(a: &[&str], seed: u64) -> Result<(), String> {
    let value = |name: &str, default: u64| Ok::<_, String>(num(a, name)?.unwrap_or(default).to_string());
    let mut c = crate::cargo();
    c.args(["test", "-p", "bicraft-engine", "--lib"]);
    if a.contains(&"--release") {
        c.arg("--release");
    }
    c.args([ANSWERS, "--", "--nocapture"]);
    c.env("BICRAFT_UNSEEN_SEED", seed.to_string());
    c.env("BICRAFT_UNSEEN_ROWS", value("--rows", 4_000)?);
    c.env("BICRAFT_UNSEEN_MODELS", value("--models", KINDS.len() as u64)?);
    c.env("BICRAFT_UNSEEN_SECONDS", value("--seconds", 60)?);
    c.env("BICRAFT_UNSEEN_COMPOSED", u8::from(composed(a)?).to_string());
    crate::run(
        c,
        &format!("cargo test -p bicraft-engine {ANSWERS} (seed {seed})"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use models::{Codes, Table, Use, Words};

    /// Whatever the seed, a run holds the cases the bench is made for: no seed judges less.
    #[test]
    fn any_seed_draws_every_case_between_its_models() {
        for seed in [1, 2, 3, 77, 910_111] {
            let all: Vec<Model> = KINDS
                .iter()
                .map(|k| models::model(k, seed, 100_000).unwrap())
                .collect();
            let model = |of: &dyn Fn(&Model) -> bool| assert!(all.iter().any(of), "seed {seed}");
            let column = |of: &dyn Fn(&Table, &models::Column) -> bool| {
                let any = all
                    .iter()
                    .flat_map(|m| &m.tables)
                    .any(|t| t.columns.iter().any(|c| of(t, c)));
                assert!(any, "seed {seed}");
            };
            assert!(all.len() >= 12);
            // how the tables are related
            model(&|m| m.tables.len() == 1 && m.tables[0].columns.len() >= 200);
            model(&|m| m.views.len() >= 3);
            model(&|m| m.links.iter().any(|l| l.many));
            model(&|m| m.links.iter().any(|l| l.both));
            model(&|m| m.links.iter().any(|l| !l.active));
            model(&|m| m.views.iter().any(|v| v.by.iter().any(|f| f.reach == Reach::Far)));
            model(&|m| m.views[0].tree.is_some());
            model(&|m| {
                let fact = m.views[0].rows;
                m.links
                    .iter()
                    .any(|l| l.active && m.tables[l.to.0].rows > 2 * fact)
            });
            // keys the dimension lacks
            model(&|m| {
                let card = |l: &models::Link| m.tables[l.from.0].columns[l.from.1].card;
                m.links.iter().any(|l| !l.many && card(l) > m.tables[l.to.0].rows)
            });
            // what the storage sees
            column(&|_, c| c.blanks == 0);
            column(&|_, c| c.blanks >= 950);
            column(&|t, c| c.usage == Use::Id && c.card == t.rows);
            column(&|t, c| c.codes == Codes::Sorted && t.rows == 100_000);
            column(&|_, c| matches!(c.codes, Codes::Nearly(_)));
            column(&|_, c| matches!(c.words, Words::Money { first, .. } if first < 0));
            column(&|_, c| matches!(c.words, Words::Real { down, .. } if down >= 1e6));
            column(&|_, c| matches!(c.words, Words::Moment { .. }));
            column(&|_, c| matches!(c.words, Words::Day { weekdays: true, .. }));
            // what real data has (REAL.md)
            column(&|t, c| c.grows.is_some_and(|h| h.len > 0) && t.rows == 100_000);
            column(&|t, c| matches!(c.words, Words::Real { .. }) && c.card * 6 >= t.rows);
            column(&|_, c| matches!(c.codes, Codes::Within(..)) && c.odd.is_some());
            column(&|_, c| c.blanks_by.is_some());
            column(&|_, c| c.blanks == 998);
            column(&|t, c| {
                c.usage == Use::Key
                    && matches!(c.codes, Codes::Sparse(_) | Codes::Sorted)
                    && t.rows == 100_000
            });
            model(&|m| !m.marks.is_empty());
        }
    }

    /// The rows of a register grow in number with the years and nearly none falls in one of them; the values of
    /// a reading depend on what it measures, and its blanks on its source.
    #[test]
    fn the_rows_have_what_the_real_ones_showed() {
        let of = |kind: &str, table: &str, column: &str| {
            let m = models::model(kind, 7, 40_000).unwrap();
            let t = m.tables.into_iter().find(|t| t.name == table).unwrap();
            let at = t.columns.iter().position(|c| c.name == column).unwrap();
            let rows = (0..t.rows).map(|k| {
                let mut line = String::new();
                t.write_row(k, &mut line);
                line.split(',').map(str::to_string).collect::<Vec<String>>()
            });
            (rows.collect::<Vec<_>>(), at)
        };
        let mut years: BTreeMap<String, usize> = BTreeMap::new();
        let (rows, day) = of("captures", "Captures", "Taken on");
        for r in &rows {
            *years.entry(r[day][..4].to_string()).or_default() += 1;
        }
        let n: Vec<usize> = years.values().copied().collect();
        assert!((29..=51).contains(&n.len()), "{years:?}");
        let (early, late) = (&n[..5], &n[n.len() - 6..n.len() - 1]);
        assert!(2 * early.iter().sum::<usize>() < late.iter().sum(), "{years:?}");
        let (rows, value) = of("gauges", "Observations", "Reading");
        let mut ranges: BTreeMap<&str, (i64, i64)> = BTreeMap::new();
        for r in rows.iter().filter(|r| r[value] != "-9999") {
            let x: i64 = r[value].parse().unwrap();
            let e = ranges.entry(&r[2]).or_insert((x, x));
            *e = (e.0.min(x), e.1.max(x));
        }
        let mut all: Vec<(i64, i64)> = ranges.into_values().collect();
        all.sort_unstable();
        assert!(
            all.len() > 20 && all.windows(2).all(|w| w[0].1 < w[1].0),
            "{all:?}"
        );
        let (rows, hour) = of("gauges", "Observations", "Hour");
        let mut blanks: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for r in &rows {
            let e = blanks.entry(&r[5]).or_default();
            *e = (e.0 + usize::from(r[hour].is_empty()), e.1 + 1);
        }
        assert!(blanks.values().any(|b| b.0 == b.1), "{blanks:?}");
        assert!(blanks.values().any(|b| b.0 == 0), "{blanks:?}");
    }

    #[test]
    fn a_seed_always_writes_the_same_rows_and_another_one_others() {
        let rows = |seed: u64| {
            let mut all = String::new();
            for m in KINDS.iter().filter_map(|k| models::model(k, seed, 1_000)) {
                for t in &m.tables {
                    (0..t.rows.min(50)).for_each(|k| t.write_row(k, &mut all));
                }
            }
            all
        };
        assert_eq!(rows(5), rows(5));
        assert_ne!(rows(5), rows(6));
    }

    /// Each query has its like on the star, which reads nothing but the star.
    #[test]
    fn every_model_has_twenty_queries_and_each_a_like_on_the_star() {
        let star = star(1_000_000);
        let mut kinds = std::collections::BTreeSet::new();
        for kind in KINDS {
            let m = models::model(kind, 4, 1_000_000).unwrap();
            let all = listed(kind, &m.views, 4, &star);
            assert!(all.len() >= 20, "{kind}");
            for q in &all {
                kinds.insert(str_of(q, "kind").to_string());
                let like = str_of(q, "like");
                for name in like.split('\'').skip(1).step_by(2) {
                    let known = ["Ventes", "Produit", "Magasin", "Calendrier"];
                    assert!(known.contains(&name), "{like}");
                }
                assert!(str_of(q, "dax").contains("EVALUATE"));
            }
        }
        assert_eq!(kinds.len(), asks::Kind::ALL.len(), "{kinds:?}");
    }

    /// The largest loss comes first, small ones and level queries stay out, and what gave no time
    /// or changes with the threads is said.
    #[test]
    fn the_report_lists_the_largest_loss_first() {
        let dir = crate::tempdir::TempDir::new("unseen-report");
        let runs =
            |ms: f64, answer: &str| json!({"cold_s": ms / 1e3, "warm_s": 1e-4, "answer": answer, "path": {}});
        let query = |id: &str, ms: f64, like: f64| {
            json!({"id": id, "kind": "by one column", "rows_read": 1_000_000, "like_rows": 1_000_000,
                "runs": {"4": runs(ms, "a")}, "like_runs": {"4": runs(like, "b")}})
        };
        let mut moving = query("moves", 1.0, 1.0);
        moving["runs"]["1"] = runs(1.0, "other");
        moving["like_runs"]["1"] = runs(1.0, "b");
        let mut refused = query("refused", 1.0, 1.0);
        refused["runs"]["4"] = json!({"first_s": 1.0, "error": "too many groups"});
        let m = json!({"kind": "wide", "rows": 1_000_000, "queries": [
            query("level", 50.0, 40.0), query("short", 1.0, 0.1), query("slow", 90.0, 10.0),
            query("both", 800.0, 700.0), query("slowest", 900.0, 100.0), moving, refused]});
        std::fs::create_dir_all(dir.join("1000000")).unwrap();
        std::fs::write(dir.join("1000000").join("wide-1.json"), m.to_string()).unwrap();
        let md = report(&dir, 3.0).unwrap();
        let at = |what: &str| md.find(&format!("| {what} |"));
        assert!(at("slowest").unwrap() < at("slow").unwrap(), "{md}");
        assert_eq!((at("level"), at("short"), at("moves")), (None, None, None));
        // one as slow on the star is no loss, and is said apart
        assert!(
            at("both").unwrap() > md.find("Slow on the star too").unwrap(),
            "{md}"
        );
        assert!(md.contains("too many groups"), "{md}");
        assert!(md.contains("moves, 1000000 rows: the answer changes"), "{md}");
    }
}
