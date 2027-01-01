//! Workspace tooling: `cargo xtask <command>`.
//!
//! Pure Rust (std + serde_json). External tools (`cargo`, `wsl.exe`) are
//! invoked through `std::process::Command`. Child processes inherit the
//! environment, so `CARGO_TARGET_DIR` set by the caller applies to them too.

#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

/// What the programs measured in-process use themselves (apps/bicraft-cli/src/main.rs).
#[cfg(all(target_os = "linux", feature = "bench"))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod assets;
mod bench;
mod ci;
mod codemap;
mod command_reference;
mod commands_ui;
mod comment_links;
mod conc_bench;
mod conflicts;
mod corpus;
mod csv_bench;
mod deny;
mod deploy;
mod desktop_session;
mod dist;
mod doc_commands;
mod docs_check;
mod doctest_crates;
mod engine_bench;
mod engine_test;
mod engine_unseen;
mod engine_variants;
mod fake_serve;
mod first;
mod font_subset;
mod geo_bundle;
mod geo_names;
mod geo_places;
mod geo_regions;
mod heavy;
mod idp_check;
mod inspiration;
mod lang;
mod layers;
mod load;
mod messages;
mod open_bench;
mod oracles;
mod page_index;
mod page_length;
mod page_log;
mod parity;
mod parts;
mod pkg_oracle;
mod plan_check;
mod profiles;
mod rcmp;
mod readers;
mod sbom;
mod schema_watch;
#[cfg(target_os = "linux")]
mod small_machine;
mod temp_dirs;
#[cfg(test)]
#[path = "../../testsupport/tempdir.rs"]
mod tempdir;
mod templates;
mod ui_speed;
mod uilang;
mod visuals_speed;
mod webcheck;
mod webui;
mod work_counts;
mod wsl;

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

const USAGE: &str = "\
usage: cargo xtask <command>

commands:
  ci [lint] [test] [webui] [--no-nextest]
                  the gate (docs/dev/checks.md): lint = fmt --check, conflicts, layers, docs,
                  module-docs, temp-dirs, messages, assets, lang, profiles, clippy -D warnings,
                  fuzz-target check;
                  test = the tests
                  without the heavy ones
                  (cargo-nextest when installed, else cargo test) and the doctests; webui =
                  wasm32 check.
                  No group runs all three; stops at the first failure
  heavy [--list|--filter-out]
                  the heavy tests only, with their long loops (nightly; docs/dev/checks.md)
  work-counts [--instructions] [--accept]
                  what some sixty questions cost the DAX evaluator (rows, blocks, passes, steps,
                  bytes) against the reviewed counts, a test of the ordinary suite; --accept
                  writes the new ones; --instructions counts the processor's, under valgrind
                  (Linux; nightly; docs/dev/checks.md)
  assets          every file under assets/, the bundled fonts and the UI's icons have a row in
                  ATTRIBUTION.md, and no script is outside its places (part of ci lint)
  deny [ARGS]     cargo deny check (licences, sources, advisories, bans; deny.toml) when
                  cargo-deny is installed, else a note; ARGS go to `cargo deny check`
  corpus verify|fetch [--dir DIR] [--url BASE] | stage --out DIR [--dir DIR]
                  check the corpus files (BICRAFT_CORPUS) against corpus/manifest.json, or
                  download them first (the GitHub release, authenticated by GITHUB_TOKEN or
                  `gh auth token`; network; docs/dev/corpus.md); stage copies them under their
                  release asset names and prints the upload command (never runs it)
  layers          enforce the crate dependency layering (AGENTS.md layer table)
  map [--out DIR] [--dupes]
                  the code map: per crate and module, lines, roles, public items, commands,
                  fan-in/fan-out and hubs, longest and deepest functions, to target/code-map.md
                  and .json (derived, not committed); --dupes adds near-duplicates, same-purpose
                  pairs and unused items, ranked with git churn (docs/dev/architecture.md)
  lang [--check | --prune | --new TAG NAME]
                  the interface's phrases in the catalogue files of crates/ui/lang/: the template,
                  the French, the missing phrases of each language and what it lacks; --check
                  writes nothing (part of ci lint; docs/dev/translating.md)
  messages        errors' texts can be read: no run of spaces, no value as the program writes it;
                  --list prints them all
  temp-dirs       temporary folders come from the guards that remove them, not from a direct
                  `temp_dir()` (testsupport/tempdir.rs, bicraft_env::scratch; part of ci lint)
  module-docs [--list]
                  every non-test module has a `//!` first line and a `//! Role:` line in the words
                  of xtask/vocabulary.toml, except xtask/map-undocumented.txt (part of ci lint);
                  --list prints today's list of the modules without them
  docs            committed Markdown checks: no Power BI Desktop timing or speed-up
                  (docs/dev/interoperability.md); the counts of standing.md up to date
  doc-commands [--bin PATH] [--only TEXT] [--list]
                  run the bicraft-cli lines and MCP calls of the README, docs/ and skills/ on
                  synthetic files, and check the options and parameters they name (docs/dev/checks.md)
  commands-ui [--check]
                  write docs/agents/commands-ui.md, the placement table of every engine command (ribbon
                  tab and group, menu or palette, label, icon, shortcut, needs) from commands.rs, and
                  docs/agents/commands.md, their parameters
  parity [--check]
                  count the rows of docs/standing.md again and write its headline and summary
                  (--check: fail if stale)
  plan-check [--check|--write] [--base REF]
                  planning docs (not part of ci): gaps.md rows against gaps-open.md entries and
                  history/gaps-done.md, every relative Markdown link and anchor, ROADMAP.md's
                  open-gap counts (--write rewrites them), a new progress-log line when gaps.md changed
                  since the merge base with main (docs/dev/checks.md)
  templates import --from DIR [--from DIR]... | inspiration | thumbs | gallery | visuals | check
                  the built-in report templates (crates/templates/templates/; docs/dev/templates.md): import
                  the design batches, render the thumbnails or every English page for the docs
                  gallery, replay and validate every template
  visuals-speed [--points 10,1000,10000,100000] [--only TEXT,TEXT] [--runs 5] [--browser CHROMIUM] [--no-renderer]
                  [--json FILE] [--against FILE] [--pictures DIR] [--snapshots DIR]
                  each visual's time from its rows to its picture, the query apart: by the renderer,
                  and BIcraft's own as packaged, in a browser; marks what is over the aim or the limit,
                  and what is slower than in the run saved in FILE (re-runs xtask in release with
                  --features bench; docs/dev/visuals-speed.md)
  ui-speed --base REV [--runs 3] [--same-suite] [--clean]
                  the UI speed tests of REV and of the working tree, built in release under
                  <target>/ui-speed and run in turns: medians, ranges and ratios, marked when
                  the ranges part and the medians are 10 % apart (docs/dev/checks.md); --clean
                  removes those builds
  test            cargo test --workspace
  engine-test [FILTER...] [--changed] [--memory SIZE] [--list]
                  a few of the engine's unit tests without building the others, for the time of the
                  work: those whose file or name holds FILTER, or those of the engine's files that
                  git says changed; says how many it left out (docs/dev/checks.md)
  webui [--out DIR] [--wasm-opt]
                  the browser app bundle (apps/bicraft-web for wasm32 + wasm-bindgen; docs/dev/interface.md)
  webui check     cargo check of the browser app for wasm32 (skipped without the target)
  webcheck record|check [--dir DIR] [--bicraft PATH] [--only WALK] [--tolerance N] [--max-diff F]
                  web viewer walkthroughs and screenshot comparisons with Craft Anything, a
                  local development aid; skipped without it; not part of ci (docs/dev/checks.md)
  bench [--quick] [--real] [--real-file PATH] [--filter TEXT] [--json PATH]
                  [--no-build] [--cli-only] [--keep]
                  performance benchmarks, in-process and through the release CLI
                  (re-runs xtask in release with --features bench; docs/dev/benches.md)
  bench everyday [--rows N,N,...] [--runs 5] [--dir DIR] [--json PATH]
                  what a user does with a report of each size: open, turn a page, click a slicer,
                  change, save, refresh; time and memory (the figures of docs/benchmarks.md)
  bench recent gen --rows N --out DIR | run --data DIR [--pg HOST:PORT/DB] [--runs 5] [--filter TEXT]
                  the recent features: PostgreSQL DirectQuery and import, refresh per connector,
                  the Power Query editor, PDF and data export (docs/dev/benches.md, Recent features)
  engine-bench gen|bicraft|rounds|merge|compare|check|queries ARGS
                  bicraft's DAX evaluator on generated data and queries; results checked
                  against reference answers (xtask/engine-bench; docs/dev/benches.md)
  engine-bench unseen models|gen|run|report|answers ARGS
                  the same on fourteen unlike models drawn from a seed, each query beside its
                  like on that data (docs/dev/benches.md, Data nobody tuned for)
  fake-serve KIND --port 18000..18199 [--user NAME] [--cred FILE] [--plain] [--cert PEM --key PEM]
                  one of BIcraft's scripted database servers on a loopback port with a synthetic
                  catalogue, logging what a client sends (re-runs xtask with --features fakes;
                  docs/formats/desktop-connectors.md)
  idp-check [--keycloak DIR] [--dex FILE] [--oauth2-proxy FILE] [--bin BICRAFT]
                  `bicraft-cli serve` and BIcraft's own sign-in against real identity providers
                  run on loopback; skipped with a note without one (re-runs xtask with --features
                  idp; docs/dev/auth.md, Checked against real providers)
  csv-bench --csv FILE [--reader m|csv] [--runs N]
                  time and peak memory of the CSV ingestion over the engine bench's Ventes.csv
                  (re-runs xtask in release with --features bench; docs/dev/benches.md)
  small-machine gen|run ARGS
                  BIcraft's commands on large files with little memory and few cores, each in a
                  memory cgroup (Linux; docs/dev/benches.md, Large files on a small machine)
  open-bench all|report --work DIR [--rows 1000000,10000000] [--runs 5]
                  BIcraft against DuckDB, Polars, DataFusion, pandas and PBIXRay on the engine
                  bench's data: loads, queries, a table read from a .pbix, peak memory (Linux;
                  oracles/open-bench/RESULTS.md)
  open-bench set --work DIR --set SEED|weather|scenes|flights, open-bench join DIR/sets/...
                  one set of data whole beside DuckDB, Polars and DataFusion, loading and memory
                  counted; then one table of the sets of several machines
  concurrency-bench --bin BICRAFT --data FILE.pbix [--base-bin B] [--parallel N] [--rounds R]
                  N identical queries at once on one workspace of `bicraft-cli serve`, reads
                  serialized against side by side, answers compared (docs/dev/benches.md)
  load --bin BICRAFT [--clients 1,8,32,128] [--duration SECS] [--mix KIND=W,...] [--json OUT]
                  N clients with API tokens on one workspace of `bicraft-cli serve`: viewer reads
                  and MCP calls; throughput, latency percentiles, errors, peak memory
                  (docs/dev/web-deployment.md, Load tests)
  readers gen --rows N --out DIR --bin B | run --bin B --data FILE.pbix [--readers 1,10,50]
                  [--duration SECS] [--slow DAX] [--json OUT]
                  readers of one report on `bicraft-cli serve`, some held to model roles, some gone in
                  the middle: response times, memory, threads, refusals, answers compared with a lone
                  reader's (docs/dev/web-deployment.md, Many readers)
  render-compare DESKTOP_DIR OURS_DIR LAYOUT.json [--json] [--diff DIR]
                  [--min-sim X] [--floors FILE]
                  per-visual scores of `bicraft-cli render` against Power BI Desktop
                  captures (tools/render-oracle/README.md; docs/dev/render.md)
  oracle-gen synth|grids|parts|slicers|expand|kpis|states|interactions ARGS
                  synthetic reports of the render oracle (tools/render-oracle/README.md)
  font-subset IN.ttf OUT.ttf CHARS
                  a glyph subset of a TrueType font (the UI's symbol face; docs/dev/interface.md)
  geo-bundle SRC.geojson | --basemap DIR | --regions DIR | --places DIR
                  the country outlines of the offline maps, or the 1:50m layers of the open
                  basemap, from Natural Earth (docs/formats/maps.md)
  desktop-session make|again|check DIR [--bin BICRAFT]
                  everything that waits for Power BI Desktop, in one sitting: the files, the
                  questions and the form; file 3, from the one Desktop saved; the answers against
                  BIcraft's (docs/dev/desktop-session.md)
  dax-corpus [--check]
                  write (or check) crates/dax/tests/oracle/corpus.json (docs/dev/dax-oracle.md)
  metadata-edit EDIT IN.json OUT.json
                  one TMSL edit of the metadata oracle (docs/formats/metadata-sqlitedb.md)
  storage-compare CASE.dmv.json CASE.stats.json [--verbose]
                  model.storage_stats against the engine storage DMVs (docs/formats/vertipaq-stats.md)
  tmdl-model [LEVEL] [--out FILE]
                  the synthetic TMSL model of the TMDL oracle (docs/formats/tmdl.md)
  oracle-gen uilang OUT.pbix COMMANDS.json LAYOUT.json [CULTURE]
                  write the UI-language oracle report's `bicraft-cli run` commands
                  (auto titles, aggregation names, (Blank), Total, empty visuals, formats)
  layout-oracle gen|install DIR
                  synthetic legacy reports for the legacy -> PBIR oracle (G13;
                  docs/formats/legacy-layout-bb.md, oracles/layout-oracle)
  pkg-oracle observe PATH [--json] | mutate BASE.pbit BASE.pbix PROJECT_DIR OUT_DIR
                  structure of a PBIX/PBIT/PBIP (never content), or one variant per
                  packaging fact for Desktop (oracles/packaging-oracle;
                  docs/formats/packaging-verification.md)
  schema-watch [--json] [--no-diff]
                  compare the $schema versions bicraft writes and vendors with the ones
                  Microsoft publishes (network; exit 0 ok, 1 action needed, 2 failure;
                  docs/dev/checks.md)
  deploy check|smoke|kind-smoke|controller-smoke [ARGS]
                  Kubernetes packaging of `bicraft-cli serve`: static checks of deploy/, a
                  container-free smoke test, the kind/Helm flow, the workspace controller in
                  kind (docs/dev/kubernetes.md)
  sbom [--out FILE]
                  CycloneDX 1.5 JSON bill of materials of bicraft and bicraft-cli: every crate of
                  their graphs for the release targets, with licence, purl and Cargo.lock checksum;
                  same bytes every run (a timestamp only from SOURCE_DATE_EPOCH); stdout by
                  default (docs/dev/checks.md)
  dist [--out DIR] [--only windows|linux] [--no-build] [--no-smoke]
                  release archives (zip, tar.gz, SHA256SUMS) of the bicraft-cli binary in a
                  folder outside the repo (default ~/bicraft-dist); Linux built in WSL;
                  smoke-tested from the extracted archives (docs/dev/releasing.md)
  wsl [ci|test|layers|heavy] [ARGS]
                  run that xtask command (default: ci) inside WSL Ubuntu with a
                  Linux-side target dir (~/target/bicraft, or $BICRAFT_WSL_TARGET_DIR);
                  on Linux, run it locally
  help            show this message
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "schema-watch") {
        return schema_watch::cmd(args.get(1..).unwrap_or(&[]));
    }
    let result = match args.first().map(String::as_str) {
        Some("assets") => assets::cmd(),
        Some("bench") => bench::cmd_bench(args.get(1..).unwrap_or(&[])),
        Some("ci") => ci::cmd(args.get(1..).unwrap_or(&[])),
        Some("work-counts") => work_counts::cmd(args.get(1..).unwrap_or(&[])),
        Some("heavy") => ci::cmd_heavy(args.get(1..).unwrap_or(&[])),
        Some("engine-bench") => engine_bench::cmd(args.get(1..).unwrap_or(&[])),
        Some("engine-test") => engine_test::cmd(args.get(1..).unwrap_or(&[])),
        Some("concurrency-bench") => conc_bench::cmd(args.get(1..).unwrap_or(&[])),
        Some("corpus") => corpus::cmd(args.get(1..).unwrap_or(&[])),
        Some("csv-bench") => csv_bench::cmd(args.get(1..).unwrap_or(&[])),
        Some("fake-serve") => fake_serve::cmd(args.get(1..).unwrap_or(&[])),
        Some("font-subset") => font_subset::cmd(args.get(1..).unwrap_or(&[])),
        Some("geo-bundle") => geo_bundle::cmd(args.get(1..).unwrap_or(&[])),
        Some("lang") => lang::cmd(args.get(1..).unwrap_or(&[])),
        Some("layers") => cmd_layers(),
        Some("load") => load::cmd(args.get(1..).unwrap_or(&[])),
        Some("map") => codemap::cmd(args.get(1..).unwrap_or(&[])),
        Some("messages") => messages::cmd(args.get(1..).unwrap_or(&[])),
        Some("temp-dirs") => temp_dirs::cmd(),
        Some("module-docs") => codemap::modules::cmd(args.get(1..).unwrap_or(&[])),
        Some("idp-check") => idp_check::cmd(args.get(1..).unwrap_or(&[])),
        Some("layout-oracle") => oracles::cmd_layout_oracle(args.get(1..).unwrap_or(&[])),
        Some("deny") => deny::cmd(args.get(1..).unwrap_or(&[])),
        Some("deploy") => deploy::cmd(args.get(1..).unwrap_or(&[])),
        Some("dist") => dist::cmd(args.get(1..).unwrap_or(&[])),
        Some("doc-commands") => doc_commands::cmd(args.get(1..).unwrap_or(&[])),
        Some("docs") => docs_check::cmd(),
        Some("desktop-session") => desktop_session::cmd(args.get(1..).unwrap_or(&[])),
        Some("dax-corpus") => oracles::cmd_dax_corpus(args.get(1..).unwrap_or(&[])),
        Some("metadata-edit") => oracles::cmd_metadata_edit(args.get(1..).unwrap_or(&[])),
        #[cfg(target_os = "linux")]
        Some("small-machine") => small_machine::cmd(args.get(1..).unwrap_or(&[])),
        Some("open-bench") => open_bench::cmd(args.get(1..).unwrap_or(&[])),
        Some("oracle-gen") if args.get(1).is_some_and(|a| a == "uilang") => {
            uilang::cmd(args.get(2..).unwrap_or(&[]))
        }
        Some("oracle-gen") => oracles::cmd_gen(args.get(1..).unwrap_or(&[])),
        Some("plan-check") => plan_check::cmd(args.get(1..).unwrap_or(&[])),
        Some("parity") => parity::cmd(args.get(1..).unwrap_or(&[])),
        Some("commands-ui") => commands_ui::cmd(args.get(1..).unwrap_or(&[])),
        Some("pkg-oracle") => pkg_oracle::cmd(args.get(1..).unwrap_or(&[])),
        Some("readers") => readers::cmd(args.get(1..).unwrap_or(&[])),
        Some("render-compare") => rcmp::cmd(args.get(1..).unwrap_or(&[])),
        Some("sbom") => sbom::cmd(args.get(1..).unwrap_or(&[])),
        Some("storage-compare") => oracles::cmd_storage_compare(args.get(1..).unwrap_or(&[])),
        Some("templates") => templates::cmd(args.get(1..).unwrap_or(&[])),
        Some("test") => cmd_test(),
        Some("ui-speed") => ui_speed::cmd(args.get(1..).unwrap_or(&[])),
        Some("tmdl-model") => oracles::cmd_tmdl_model(args.get(1..).unwrap_or(&[])),
        Some("visuals-speed") => visuals_speed::cmd(args.get(1..).unwrap_or(&[])),
        Some("webcheck") => webcheck::cmd(args.get(1..).unwrap_or(&[])),
        Some("webui") => webui::cmd(args.get(1..).unwrap_or(&[])),
        Some("wsl") => cmd_wsl(args.get(1..).unwrap_or(&[])),
        Some("-h" | "--help" | "help") | None => {
            print!("{USAGE}");
            Ok(())
        }
        Some(other) => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Workspace root (parent of the xtask crate).
fn root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().unwrap_or(manifest).to_path_buf()
}

fn cargo() -> Command {
    let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    c.current_dir(root());
    c
}

fn run(mut cmd: Command, what: &str) -> Result<(), String> {
    eprintln!("$ {what}");
    let status = cmd
        .status()
        .map_err(|e| format!("{what}: failed to spawn: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{what}: exited with {status}"))
    }
}

fn run_cargo(args: &[&str]) -> Result<(), String> {
    let mut c = cargo();
    c.args(args);
    run(c, &format!("cargo {}", args.join(" ")))
}

fn metadata() -> Result<serde_json::Value, String> {
    let out = cargo()
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed:\n{}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    serde_json::from_slice(&out.stdout).map_err(|e| format!("cargo metadata: bad JSON: {e}"))
}

fn cmd_layers() -> Result<(), String> {
    let crates = layers::from_metadata(&metadata()?)?;
    println!("Dependency layering (AGENTS.md layer table)\n");
    println!("{:<20} {:<14} workspace deps", "crate", "layer");
    for c in &crates {
        let ws: Vec<String> = c
            .deps
            .iter()
            .filter(|d| d.workspace)
            .map(|d| {
                let k = match d.kind {
                    layers::DepKind::Normal => "",
                    layers::DepKind::Dev => " (dev)",
                    layers::DepKind::Build => " (build)",
                };
                format!("{}{k}", d.name.strip_prefix("bicraft-").unwrap_or(&d.name))
            })
            .collect();
        println!(
            "{:<20} {:<14} {}",
            c.name,
            layers::describe(layers::classify(&c.name)),
            ws.join(", ")
        );
    }
    let violations = layers::check(&crates);
    println!();
    if violations.is_empty() {
        println!("OK: {} crates, no layering violations.", crates.len());
        Ok(())
    } else {
        println!("{} violation(s):", violations.len());
        for v in &violations {
            println!("  - {v}");
        }
        Err(format!("{} layering violation(s)", violations.len()))
    }
}

fn cmd_test() -> Result<(), String> {
    run_cargo(&["test", "--workspace"])
}

fn cmd_wsl(args: &[String]) -> Result<(), String> {
    let sub = args.first().map(String::as_str).unwrap_or("ci");
    let rest = args.get(1..).unwrap_or(&[]);
    if !matches!(sub, "ci" | "test" | "layers" | "heavy") {
        return Err(format!(
            "wsl: unsupported command `{sub}` (expected ci, test, layers or heavy)"
        ));
    }
    if !cfg!(windows) {
        return match sub {
            "ci" => ci::cmd(rest),
            "heavy" => ci::cmd_heavy(rest),
            "test" => cmd_test(),
            _ => cmd_layers(),
        };
    }
    let repo = wsl::to_wsl_path(&root().to_string_lossy())?;
    let mut all = vec![sub.to_owned()];
    all.extend(rest.iter().cloned());
    let script = wsl::script_args(&repo, &all);
    eprintln!("$ wsl.exe -d Ubuntu -- bash -lc {script}");
    let mut c = Command::new("wsl.exe");
    // `--exec` hands argv to bash directly (no extra shell re-parsing).
    c.args(["-d", "Ubuntu", "--exec", "bash", "-lc", &script]);
    // A Windows-side target dir means nothing inside WSL; the script sets its own.
    c.env_remove("CARGO_TARGET_DIR");
    run(c, &format!("wsl ({})", all.join(" ")))
}
