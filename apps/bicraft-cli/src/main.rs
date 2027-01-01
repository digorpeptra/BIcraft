//! The `bicraft-cli` command-line tool.
//!
//! `cli_spec.rs` lists the subcommands with their options, a note and an example: the source of
//! `bicraft-cli help`, of the argument check and of the shell completions.
//!
//! JSON goes to stdout, errors to stderr. Exit codes: 0 success / valid, 1 invalid or a command
//! failed, 2 usage or I/O error (docs/agents/cli.md).
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

use bicraft_engine::{Session, batch_refs};
use serde_json::{Map, Value, json};

/// Gives back to the system the memory queries free, which the system's allocator keeps
/// (docs/dev/memory-and-files.md, "What the allocator keeps").
#[cfg(target_os = "linux")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// Writes a line to stdout ([`out::line`]).
macro_rules! outln {
    ($($arg:tt)*) => { $crate::out::line(format_args!($($arg)*)) };
}

/// Writes a line to stderr; one that cannot be written is lost, never a panic (`eprintln!` is one
/// when stderr is closed).
macro_rules! errln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

mod cli_args;
mod cli_spec;
mod completions;
mod controller_cmd;
mod diff_cmd;
mod env_cmd;
mod files;
mod hints;
mod import_cmd;
mod merge_cmd;
mod out;
mod refresh_cmd;
mod render_cmd;
mod serve_cmd;
mod setup;
mod stop;
#[cfg(test)]
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
mod test_cmd;
mod ui_cmd;
mod view_cmd;

/// Stack of the worker thread. Windows main threads only get 1 MiB, and the DAX parser and
/// binder recurse (bounded) on nested expressions.
const STACK_BYTES: usize = 64 * 1024 * 1024;

const OK: u8 = 0;
const INVALID: u8 = 1;
const USAGE_ERROR: u8 = 2;

/// A failure: exit code plus message for stderr.
type Failure = (u8, String);

/// Whether the arguments were wrong ([`usage`]), so that the message ends with where the help is.
static MISUSED: AtomicBool = AtomicBool::new(false);

/// The failure of a wrong command line; an unreadable file is a plain `USAGE_ERROR`.
fn usage(msg: impl Into<String>) -> Failure {
    MISUSED.store(true, Ordering::Relaxed);
    (USAGE_ERROR, msg.into())
}

/// Where the help of the subcommand is, after a message on wrong arguments.
fn hint(args: &[String], msg: &str) -> String {
    if !MISUSED.load(Ordering::Relaxed) || msg.contains("bicraft-cli help") || msg.contains("usage: ") {
        return String::new();
    }
    let name = cli_args::reached(args).unwrap_or_default();
    format!("\nbicraft: see `bicraft-cli {name} --help`")
}

/// Has the allocator of a server give back what is freed sooner than a program of one user needs: a second after, not four, and
/// by pages of 4 KiB, not of 2 MiB alone (docs/dev/memory-and-files.md, "What the allocator keeps").
fn keep_little() {
    #[cfg(target_os = "linux")]
    {
        use mimalloc::{option_get, option_set, sys};
        // (2, kept whole, is what it does when nobody says: the operator's `MIMALLOC_ALLOW_THP` stands)
        if option_get(sys::mi_option_allow_thp) == 2 {
            option_set(sys::mi_option_allow_thp, 1);
        }
        option_set(sys::mi_option_arena_purge_mult, 1);
    }
}

fn main() -> ExitCode {
    bicraft_http::install_crypto_provider();
    // what does not fit in this machine's or container's memory is refused, not killed
    bicraft_mem::follow_system();
    #[cfg(target_os = "linux")]
    bicraft_mem::set_give_back(|| mimalloc::collect(true));
    let mut args = Vec::new();
    for a in std::env::args_os().skip(1) {
        match a.into_string() {
            Ok(s) => args.push(s),
            Err(a) => {
                errln!("bicraft: argument is not valid UTF-8: {}", a.to_string_lossy());
                return ExitCode::from(USAGE_ERROR);
            }
        }
    }
    let worker = std::thread::Builder::new()
        .name("bicraft".into())
        .stack_size(STACK_BYTES)
        .spawn(move || dispatch(&args));
    let code = match worker.map(std::thread::JoinHandle::join) {
        Ok(Ok(code)) => code,
        Ok(Err(_)) => {
            errln!(
                "bicraft: internal error: a fault of bicraft-cli, not of your files; report it with the command \
                 you ran and what `bicraft-cli version` says"
            );
            USAGE_ERROR
        }
        Err(e) => {
            errln!(
                "bicraft: the system gives no more threads or memory ({e}): close other programs, then try again"
            );
            USAGE_ERROR
        }
    };
    ExitCode::from(code)
}

/// `bicraft-cli 0.1.0 (commit 0123456789ab)`; the commit comes from `build.rs` and is left out when
/// the build had no git checkout.
fn version_line() -> String {
    match option_env!("BICRAFT_GIT_COMMIT") {
        Some(c) => format!("bicraft-cli {} (commit {c})", env!("CARGO_PKG_VERSION")),
        None => format!("bicraft-cli {}", env!("CARGO_PKG_VERSION")),
    }
}

/// `bicraft-cli build-info`: what this binary was built with. Release checks (`cargo xtask dist`, the
/// container image, `cargo xtask deploy check --binary`) require `webui.embedded`.
fn build_info() -> String {
    let (js, wasm, gzip) = bicraft_view::webui::sizes();
    serde_json::json!({
        "version": env!("CARGO_PKG_VERSION"),
        "commit": option_env!("BICRAFT_GIT_COMMIT"),
        "webui": {
            "embedded": bicraft_view::webui::available(),
            "js_bytes": js,
            "wasm_bytes": wasm,
            "gzip_bytes": gzip,
        },
    })
    .to_string()
}

/// `bicraft-cli folders`: where this copy keeps its settings, state and cache: a `data` folder next
/// to the executable in portable mode (a `portable` file there), else the user's own folders.
fn folders() -> String {
    let p = bicraft_env::placement();
    let (placement, data_root) = match p {
        bicraft_env::Placement::PerUser => ("per-user", None),
        bicraft_env::Placement::Portable { root } => ("portable", Some(root)),
        bicraft_env::Placement::PortableUnwritable { root } => ("portable-unwritable", Some(root)),
    };
    let dir = |f| bicraft_env::app_dir(f).map(|d| d.display().to_string());
    serde_json::json!({
        "portable": matches!(p, bicraft_env::Placement::Portable { .. }),
        "placement": placement,
        "data_root": data_root.map(|r| r.display().to_string()),
        "note": p.note(),
        "config": dir(bicraft_env::Folder::Config),
        "state": dir(bicraft_env::Folder::State),
        "cache": dir(bicraft_env::Folder::Cache),
        "recovery": bicraft_engine::RecoveryConfig::default_dir().map(|d| d.display().to_string()),
    })
    .to_string()
}

/// The machine's time zone, read at each evaluation (daylight saving included).
pub(crate) fn machine_clock() -> bicraft_engine::LocalClock {
    bicraft_engine::LocalClock::Zone(std::sync::Arc::new(
        bicraft_locale::calendar::machine_offset_minutes,
    ))
}

fn dispatch(args: &[String]) -> u8 {
    let rest = args.get(1..).unwrap_or(&[]);
    // M's local clock (`DateTime.LocalNow()`): the machine's time zone, as in Desktop; a server
    // keeps UTC, as the Power BI service does, unless `--local-offset` says otherwise
    if !matches!(args.first().map(String::as_str), Some("serve" | "controller")) {
        bicraft_engine::set_local_clock(machine_clock());
        if let Some(why) = bicraft_locale::calendar::zone_not_found() {
            errln!("bicraft: {why}");
        }
        // the proxy the user chose in the app; a server's and a controller's is their operator's
        bicraft_engine::network::follow_saved();
    }
    let result = match cli_args::check(args) {
        Ok(cli_args::Asked::Run) => {
            let name = args.first().map_or("", String::as_str);
            stop::run(name, || run_subcommand(args, rest))
        }
        Ok(cli_args::Asked::Help(of)) => {
            outln!("{}", cli_args::help(&of));
            Ok(OK)
        }
        Err(e) => Err(e),
    };
    match result {
        Ok(code) => code,
        Err((code, msg)) => {
            let sub = cli_args::reached(args).and_then(|w| cli_spec::SUBS.iter().find(|s| s.name == w));
            let msg = sub.map_or_else(|| msg.clone(), |s| hints::in_options(s, &msg));
            errln!("bicraft: {}{}", bicraft_env::files::plain(&msg), hint(args, &msg));
            code
        }
    }
}

fn run_subcommand(args: &[String], rest: &[String]) -> Result<u8, Failure> {
    match args.first().map(String::as_str) {
        Some("--version" | "-V" | "version") => {
            outln!("{}", version_line());
            Ok(OK)
        }
        Some("build-info") => no_more(rest).map(|()| {
            outln!("{}", build_info());
            OK
        }),
        Some("folders") => no_more(rest).map(|()| {
            outln!("{}", folders());
            OK
        }),
        Some("licenses") => no_more(rest).map(|()| {
            outln!("{}", bicraft_engine::licenses_text());
            OK
        }),
        Some("help") => cli_args::help_command(rest).map(|text| {
            outln!("{text}");
            OK
        }),
        Some("completions") => completions::completions(rest),
        Some("commands") => commands(rest),
        Some("describe") => describe(rest),
        Some("run") => run(rest),
        Some("new-project") => new_project(rest),
        Some("inspect") => inspect(rest),
        Some("rdl") => rdl(rest),
        Some("convert") => convert(rest),
        Some("diff") => diff_cmd::diff(rest),
        Some("merge") => merge_cmd::merge(rest),
        Some("merge-driver") => merge_cmd::merge_driver(rest),
        Some("import") => import_cmd::import(rest),
        Some("validate-dax") => validate_dax(rest),
        Some("validate-model") => validate_model(rest),
        Some("analyze") => analyze(rest),
        Some("usage") => usage_cmd(rest),
        Some("unused") => unused_cmd(rest),
        Some("validate-report") => validate_report(rest),
        Some("test") => test_cmd::test(rest),
        Some("sources") => env_cmd::sources(rest),
        Some("env") => env_cmd::env(rest),
        Some("validate-dax-query") => validate_dax_query(rest),
        Some("validate-m") => validate_m(rest),
        Some("dax-query") => dax_query(rest),
        Some("refresh") => refresh_cmd::refresh(rest),
        Some("mcp") => mcp(rest),
        Some("lsp") => lsp(rest),
        Some("view") => view_cmd::view(rest),
        Some("ui") => ui_cmd::ui(rest),
        Some("serve") => serve_cmd::serve(rest),
        Some("controller") => controller_cmd::controller(rest),
        Some("render") => render_cmd::render(rest),
        Some("export-pdf") => render_cmd::export_pdf(rest),
        Some("vpax") => vpax(rest),
        Some("redact") => redact(rest),
        Some("visual") => visual(rest),
        Some("setup") => setup::main(rest),
        Some(other) => Err(cli_args::unknown_subcommand(other)),
        None => Err(usage(cli_args::help(""))),
    }
}

fn print_json(v: &Value) {
    outln!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

/// Rejects anything left over after the expected positional arguments.
fn no_more(args: &[String]) -> Result<(), Failure> {
    match args.first() {
        Some(a) => Err(usage(format!("unexpected argument `{a}`"))),
        None => Ok(()),
    }
}

fn commands(args: &[String]) -> Result<u8, Failure> {
    let (flags, words): (Vec<&String>, Vec<&String>) = args.iter().partition(|a| a.starts_with("--"));
    if let Some(a) = flags.iter().find(|a| **a != "--detail").or(words.get(1)) {
        return Err(usage(format!("commands: unexpected argument `{a}`")));
    }
    let filter = words.first().map(|f| f.as_str());
    print_json(&bicraft_engine::command_listing(
        bicraft_engine::list_commands(filter),
        filter,
        !flags.is_empty(),
    ));
    Ok(OK)
}

/// The error of an id no command has, in the command line's words.
fn unknown_command(id: &str) -> String {
    bicraft_engine::unknown_command(id).replace("list_commands", "bicraft-cli commands")
}

fn describe(args: &[String]) -> Result<u8, Failure> {
    let id = args.first().ok_or_else(|| usage("describe needs a COMMAND id"))?;
    no_more(args.get(1..).unwrap_or(&[]))?;
    let cmd = bicraft_engine::find_command(id).ok_or_else(|| usage(unknown_command(id)))?;
    let v = serde_json::to_value(cmd.info()).map_err(|e| (USAGE_ERROR, e.to_string()))?;
    print_json(&v);
    Ok(OK)
}

/// The value following option `name`.
fn value<'a>(it: &mut impl Iterator<Item = &'a String>, name: &str) -> Result<&'a str, Failure> {
    it.next()
        .map(String::as_str)
        .ok_or_else(|| usage(format!("{name} needs a value")))
}

/// `ID` or `ID={JSON}` → `(id, params)`.
fn parse_cmd(spec: &str) -> Result<(String, Value), Failure> {
    let (id, params) = match spec.split_once('=') {
        Some((id, json)) => {
            let params: Value = serde_json::from_str(json)
                .map_err(|e| usage(format!("--cmd `{id}`: parameters are not valid JSON: {e}")))?;
            if !params.is_object() {
                return Err(usage(format!("--cmd `{id}`: parameters must be a JSON object")));
            }
            (id.trim(), params)
        }
        None => (spec.trim(), json!({})),
    };
    if id.is_empty() {
        return Err(usage("--cmd needs a command id"));
    }
    Ok((id.to_string(), params))
}

fn open(session: &mut Session, path: &str) -> Result<Value, Failure> {
    open_with(session, path, None)
}

/// `file.open` with an explicit PBIP data cache (`--cache-abf`).
fn open_with(session: &mut Session, path: &str, cache_abf: Option<&str>) -> Result<Value, Failure> {
    let mut params = json!({"path": path});
    if let Some(c) = cache_abf {
        params["cache_abf"] = json!(c);
    }
    execute_open(session, &params)
}

/// `file.open`; what it warns of (a save that was interrupted) goes to stderr.
fn execute_open(session: &mut Session, params: &Value) -> Result<Value, Failure> {
    let out = session.execute("file.open", params).map_err(|e| {
        let path = params.get("path").and_then(Value::as_str).unwrap_or_default();
        (USAGE_ERROR, files::explain(&[path], e))
    })?;
    say_warnings(&out);
    Ok(out)
}

/// What a command's answer warns of, on stderr.
fn say_warnings(out: &Value) {
    let list = out.get("warnings").and_then(Value::as_array);
    for w in list.into_iter().flatten() {
        errln!("bicraft: warning: {}", w.as_str().unwrap_or_default());
    }
}

fn run(args: &[String]) -> Result<u8, Failure> {
    let mut open_path = None;
    let mut save = false;
    let mut atomic = true;
    let mut steps = Vec::new();
    let mut names = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--open" => open_path = Some(value(&mut it, "--open")?),
            "--cmd" => {
                steps.push(parse_cmd(value(&mut it, "--cmd")?)?);
                names.push(None);
            }
            "--file" | "--cmd-file" => {
                for (step, name) in read_steps(value(&mut it, a)?)? {
                    steps.push(step);
                    names.push(name);
                }
            }
            "--save" => save = true,
            "--no-atomic" => atomic = false,
            other => return Err(usage(format!("run: unexpected argument `{other}`"))),
        }
    }
    if steps.is_empty() && open_path.is_none() {
        return Err(usage("run needs at least one --cmd or --file (or --open)"));
    }
    if save {
        steps.push(("file.save".to_string(), json!({})));
        names.push(None);
    }
    // references to earlier results are checked before anything runs (G208)
    if let Err((i, e)) = batch_refs::check(&steps, &names) {
        let id = steps.get(i).map_or("?", |s| s.0.as_str());
        print_json(&json!({
            "results": [],
            "failed_index": i,
            "failed_command": id,
            "rolled_back": false,
            "error": e,
        }));
        return Err((INVALID, format!("command {i} (`{id}`): {e}; no command ran")));
    }
    let mut session = Session::new();
    refresh_cmd::say_how_far(&mut session);
    let opened = open_path.is_some();
    if let Some(path) = open_path {
        open(&mut session, path)?;
    }
    let ids: Vec<String> = steps.iter().map(|s| s.0.clone()).collect();
    // Atomic: a failed step rolls the session back (files written by earlier save steps stay).
    match session.batch_with_refs(steps, &names, atomic) {
        Ok(results) => {
            print_json(&json!({"results": results}));
            session.keep_what_was_found();
            Ok(OK)
        }
        Err((i, e, results)) => {
            let id = ids.get(i).map_or("?", String::as_str);
            let e = match bicraft_engine::find_command(id) {
                Some(_) => e,
                None => unknown_command(id),
            };
            print_json(&json!({
                "results": results,
                "failed_index": i,
                "failed_command": id,
                "rolled_back": atomic,
                "error": e,
            }));
            let open = if e.contains("no model is open") && !opened {
                "; --open PATH opens a file before the first command"
            } else {
                ""
            };
            Err((INVALID, format!("command {i} (`{id}`) failed: {e}{open}")))
        }
    }
}

/// Most bytes read from a `run --file` commands file.
const MAX_COMMANDS_FILE: u64 = 256 << 20;

/// A step of a commands file and the name later steps may refer to it by.
type NamedStep = ((String, Value), Option<String>);

/// The steps of a commands file: a JSON array of `{command, params?, name?}` (or `{commands:
/// [...]}`, the MCP `batch` tool's arguments), each with its optional name; `-` reads stdin.
/// Keeps long command lines out of argv (Windows caps a command line at 32,767 characters).
fn read_steps(path: &str) -> Result<Vec<NamedStep>, Failure> {
    use std::io::Read as _;
    let mut text = String::new();
    let read = if path == "-" {
        std::io::stdin().take(MAX_COMMANDS_FILE).read_to_string(&mut text)
    } else {
        std::fs::File::open(path).and_then(|f| f.take(MAX_COMMANDS_FILE).read_to_string(&mut text))
    };
    read.map_err(|e| (USAGE_ERROR, files::explain(&[path], e.to_string())))?;
    let doc: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| usage(format!("{path}: not valid JSON: {e}")))?;
    let shape = || usage(format!("{path}: expected a JSON array of {{command, params}}"));
    let list = match &doc {
        Value::Array(a) => a,
        Value::Object(o) => match o.get("commands") {
            Some(Value::Array(a)) => a,
            _ => return Err(shape()),
        },
        _ => return Err(shape()),
    };
    let mut steps = Vec::with_capacity(list.len());
    for (i, c) in list.iter().enumerate() {
        let Some(o) = c.as_object() else {
            return Err(usage(format!(
                "{path}: entry {i} is not an object {{command, params}}"
            )));
        };
        let id = o
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| usage(format!("{path}: entry {i} needs a string `command`")))?;
        let params = match o.get("params") {
            None | Some(Value::Null) => json!({}),
            Some(p @ Value::Object(_)) => p.clone(),
            Some(_) => {
                return Err(usage(format!(
                    "{path}: entry {i} (`{id}`): `params` must be an object"
                )));
            }
        };
        if let Some(extra) = o
            .keys()
            .find(|k| !matches!(k.as_str(), "command" | "params" | "name"))
        {
            return Err(usage(format!(
                "{path}: entry {i} (`{id}`): unknown key `{extra}`"
            )));
        }
        let name = batch_refs::step_name(o).map_err(|e| usage(format!("{path}: entry {i} (`{id}`): {e}")))?;
        steps.push(((id.to_string(), params), name));
    }
    Ok(steps)
}

/// `dax-query PATH (QUERY | --file PATH)` → `file.open` + `dax.evaluate`.
fn dax_query(args: &[String]) -> Result<u8, Failure> {
    let mut positional: Vec<String> = Vec::new();
    let mut from_file: Option<String> = None;
    let mut params = serde_json::Map::new();
    let mut cache_abf = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--file" => {
                let f = value(&mut it, "--file")?;
                let text = std::fs::read_to_string(f)
                    .map_err(|e| (USAGE_ERROR, files::explain(&[f], e.to_string())))?;
                if from_file
                    .replace(text.trim_start_matches('\u{feff}').to_string())
                    .is_some()
                {
                    return Err(usage("dax-query takes one --file"));
                }
            }
            "--max-rows" | "--timeout-ms" => {
                let v = value(&mut it, a)?;
                let n: u64 = v
                    .parse()
                    .map_err(|_| usage(format!("{a} needs a positive integer, not `{v}`")))?;
                let key = if a == "--max-rows" {
                    "max_rows"
                } else {
                    "timeout_ms"
                };
                params.insert(key.into(), json!(n));
            }
            "--as-of" => {
                params.insert("as_of".into(), json!(value(&mut it, "--as-of")?));
            }
            "--no-cache-abf" => {
                params.insert("allow_cache_abf".into(), json!(false));
            }
            "--detail" => {
                params.insert("detail".into(), json!(true));
            }
            "--cache-abf" => cache_abf = Some(value(&mut it, "--cache-abf")?),
            // `--` ends options, so a query starting with `-` can be passed.
            "--" => positional.extend(it.by_ref().cloned()),
            other if other.starts_with("--") => return Err(usage(format!("unknown option `{other}`"))),
            other => positional.push(other.to_string()),
        }
    }
    let (path, query) = match (positional.as_slice(), from_file) {
        ([path], Some(q)) => (path.clone(), q),
        ([path, q], None) => (path.clone(), q.clone()),
        ([], _) => return Err(usage("dax-query needs a PATH and a QUERY (or --file QUERY.dax)")),
        ([_], None) => return Err(usage("dax-query needs a QUERY or --file QUERY.dax")),
        _ => {
            return Err(usage(
                "dax-query takes one PATH and one QUERY (quote it) or --file",
            ));
        }
    };
    params.insert("query".into(), json!(query));
    let mut session = Session::new();
    open_with(&mut session, &path, cache_abf)?;
    let v = session
        .execute("dax.evaluate", &Value::Object(params))
        .map_err(|e| (INVALID, e))?;
    print_json(&v);
    session.keep_what_was_found();
    Ok(OK)
}

fn new_project(args: &[String]) -> Result<u8, Failure> {
    let mut positional = Vec::new();
    let mut format = None;
    let mut open_path = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--format" => format = Some(value(&mut it, "--format")?),
            "--open" => open_path = Some(value(&mut it, "--open")?),
            other if other.starts_with("--") => return Err(usage(format!("unknown option `{other}`"))),
            other => positional.push(other),
        }
    }
    let [dir, name] = positional.as_slice() else {
        return Err(usage("new-project needs DIR and NAME"));
    };
    let mut session = Session::new();
    if let Some(path) = open_path {
        open(&mut session, path)?;
    }
    let mut params = json!({"dir": dir, "name": name});
    if let (Some(f), Some(o)) = (format, params.as_object_mut()) {
        o.insert("format".into(), json!(f));
    }
    let v = session
        .execute("project.new", &params)
        .map_err(|e| (USAGE_ERROR, e))?;
    print_json(&v);
    Ok(OK)
}

/// `convert IN OUT [options]` → `file.convert`.
fn convert(args: &[String]) -> Result<u8, Failure> {
    let mut positional = Vec::new();
    let mut params = serde_json::Map::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--format" => {
                params.insert("format".into(), json!(value(&mut it, "--format")?));
            }
            "--report-format" => {
                params.insert("report_format".into(), json!(value(&mut it, "--report-format")?));
            }
            "--no-cache" => {
                params.insert("cache".into(), json!(false));
            }
            "--empty-tables" => {
                params.insert("empty_tables".into(), json!(true));
            }
            "--data-root" => {
                params.insert("data_root".into(), json!(value(&mut it, "--data-root")?));
            }
            "--overwrite" => {
                params.insert("overwrite".into(), json!(true));
            }
            "--strict" => {
                params.insert("strict".into(), json!(true));
            }
            other if other.starts_with("--") => return Err(usage(format!("unknown option `{other}`"))),
            other => positional.push(other),
        }
    }
    let [from, to] = positional.as_slice() else {
        return Err(usage("convert needs IN and OUT"));
    };
    params.insert("from".into(), json!(from));
    params.insert("to".into(), json!(to));
    let mut session = Session::new();
    refresh_cmd::say_how_far(&mut session);
    let v = session
        .execute("file.convert", &Value::Object(params))
        .map_err(|e| (INVALID, files::explain(&[from, to], e)))?;
    print_json(&v);
    Ok(OK)
}

fn inspect(args: &[String]) -> Result<u8, Failure> {
    let path = args.first().ok_or_else(|| usage("inspect needs a PATH"))?;
    no_more(args.get(1..).unwrap_or(&[]))?;
    let mut session = Session::new();
    open(&mut session, path)?;
    let v = session
        .execute("file.inspect", &json!({}))
        .map_err(|e| (USAGE_ERROR, e))?;
    print_json(&v);
    Ok(OK)
}

/// `rdl PATH`: the outline of a paginated report file (`rdl.outline`).
fn rdl(args: &[String]) -> Result<u8, Failure> {
    let path = args.first().ok_or_else(|| usage("rdl needs a PATH"))?;
    no_more(args.get(1..).unwrap_or(&[]))?;
    let v = Session::new()
        .execute("rdl.outline", &json!({"path": path}))
        .map_err(|e| (USAGE_ERROR, files::explain(&[path], e)))?;
    print_json(&v);
    Ok(OK)
}

fn validate_dax(args: &[String]) -> Result<u8, Failure> {
    let mut expression = None;
    let mut model = None;
    let mut table = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--model" => model = Some(value(&mut it, "--model")?),
            "--table" => table = Some(value(&mut it, "--table")?),
            // `--` ends options, so expressions starting with `-` can be passed.
            "--" => {
                let e = it
                    .next()
                    .ok_or_else(|| usage("validate-dax needs an EXPRESSION"))?;
                if expression.replace(e.as_str()).is_some() {
                    return Err(usage("validate-dax takes one EXPRESSION (quote it)"));
                }
            }
            other if other.starts_with("--") => return Err(usage(format!("unknown option `{other}`"))),
            other => {
                if expression.replace(other).is_some() {
                    return Err(usage("validate-dax takes one EXPRESSION (quote it)"));
                }
            }
        }
    }
    let expression = expression.ok_or_else(|| usage("validate-dax needs an EXPRESSION"))?;
    let mut session = Session::new();
    if let Some(path) = model {
        open(&mut session, path)?;
        if session.model.is_none() {
            let why = session.model_error.as_deref().unwrap_or("no model found");
            return Err((USAGE_ERROR, format!("{path}: cannot read the model: {why}")));
        }
    }
    let mut params = json!({"expression": expression});
    // the engine takes a table it does not have for no table: a mistyped one must not pass
    if let (Some(t), Some(m)) = (table, &session.model)
        && !m.tables.iter().any(|x| x.name.to_lowercase() == t.to_lowercase())
    {
        let e = format!("--table: the model has no table `{t}`");
        return Err((USAGE_ERROR, hints::closest_name(&session, t, e)));
    }
    if let (Some(t), Some(o)) = (table, params.as_object_mut()) {
        o.insert("table".into(), json!(t));
    }
    let v = session
        .execute("dax.validate", &params)
        .map_err(|e| (USAGE_ERROR, e))?;
    print_json(&v);
    Ok(if v.get("valid") == Some(&Value::Bool(true)) {
        OK
    } else {
        INVALID
    })
}

/// `bicraft-cli validate-m`: m.validate (syntax and undefined names, nothing evaluated), against
/// the queries and parameters of `--model` when given. Exit 1 when invalid.
fn validate_m(args: &[String]) -> Result<u8, Failure> {
    let mut expression: Option<String> = None;
    let mut model = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let text = match a.as_str() {
            "--model" => {
                model = Some(value(&mut it, "--model")?);
                continue;
            }
            "--file" => {
                let path = value(&mut it, "--file")?;
                std::fs::read_to_string(path)
                    .map_err(|e| (USAGE_ERROR, files::explain(&[path], e.to_string())))?
            }
            "--" => it
                .next()
                .ok_or_else(|| usage("validate-m needs an EXPRESSION"))?
                .clone(),
            other if other.starts_with("--") => return Err(usage(format!("unknown option `{other}`"))),
            other => other.to_string(),
        };
        if expression.replace(text).is_some() {
            return Err(usage("validate-m takes one EXPRESSION (quote it) or --file"));
        }
    }
    let expression = expression.ok_or_else(|| usage("validate-m needs an EXPRESSION or --file"))?;
    let mut session = Session::new();
    if let Some(path) = model {
        open(&mut session, path)?;
        if session.model.is_none() {
            let why = session.model_error.as_deref().unwrap_or("no model found");
            return Err((USAGE_ERROR, format!("{path}: cannot read the model: {why}")));
        }
    }
    let v = session
        .execute("m.validate", &json!({"expression": expression}))
        .map_err(|e| (USAGE_ERROR, e))?;
    print_json(&v);
    Ok(if v.get("valid") == Some(&Value::Bool(true)) {
        OK
    } else {
        INVALID
    })
}

/// `bicraft-cli redact PATH OUT [--data] [--texts] [--pictures] [--overwrite]`, `bicraft-cli redact PATH
/// --dry-run [--data] [--texts] [--pictures]`: file.redact.
fn redact(args: &[String]) -> Result<u8, Failure> {
    let mut positional = Vec::new();
    let (mut data, mut overwrite, mut dry_run) = (false, false, false);
    let (mut texts, mut pictures) = (false, false);
    for a in args {
        match a.as_str() {
            "--data" => data = true,
            "--texts" => texts = true,
            "--pictures" => pictures = true,
            "--dry-run" => dry_run = true,
            "--overwrite" => overwrite = true,
            other if other.starts_with("--") => return Err(usage(format!("unknown option `{other}`"))),
            other => positional.push(other),
        }
    }
    let (path, out) = match positional.as_slice() {
        [path, out] if !dry_run => (path, Some(out)),
        [path] if dry_run => (path, None),
        _ => return Err(usage("redact needs PATH and OUT, or PATH and --dry-run")),
    };
    let mut session = Session::new();
    let v = session
        .execute(
            "file.redact",
            &json!({"path": path, "out": out, "data": data, "texts": texts, "pictures": pictures,
                    "overwrite": overwrite, "dry_run": dry_run}),
        )
        .map_err(|e| (INVALID, named(path, out, e)))?;
    print_json(&v);
    let check = &v["check"];
    eprintln!(
        "{}; nothing proves that it holds no secret. Kept in it, and checked by nobody ({} places, listed in \
         check.unchecked):",
        if dry_run {
            "no copy is written: this is what it would be"
        } else {
            "the copy is written"
        },
        check["unchecked_count"].as_u64().unwrap_or(0)
    );
    for kind in check["summary"].as_array().into_iter().flatten() {
        eprintln!(
            "  {:>5}  {}",
            kind["count"].as_u64().unwrap_or(0),
            kind["what"].as_str().unwrap_or_default()
        );
    }
    eprintln!("read them, and the names in check.kept, before you share it");
    Ok(OK)
}

/// A `file.redact` error about its input, which it calls by the parameter's name, with the file's.
fn named(path: &str, out: Option<&&str>, e: String) -> String {
    match out {
        Some(out) if !e.starts_with("`path`") => files::explain(&[path, out], e),
        _ => files::explain(&[path], e),
    }
}

/// `bicraft-cli vpax PATH OUT.vpax`: model.export_vpax on a file.
fn vpax(args: &[String]) -> Result<u8, Failure> {
    let mut positional = Vec::new();
    let mut overwrite = false;
    let mut model_bim = true;
    let mut cache_abf = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--overwrite" => overwrite = true,
            "--no-model-bim" => model_bim = false,
            "--cache-abf" => cache_abf = Some(value(&mut it, "--cache-abf")?),
            other if other.starts_with("--") => return Err(usage(format!("unknown option `{other}`"))),
            other => positional.push(other),
        }
    }
    let [path, out] = positional.as_slice() else {
        return Err(usage("vpax needs PATH and OUT.vpax"));
    };
    let mut session = Session::new();
    open_with(&mut session, path, cache_abf)?;
    let v = session
        .execute(
            "model.export_vpax",
            &json!({"path": out, "overwrite": overwrite, "model_bim": model_bim}),
        )
        .map_err(|e| (INVALID, e))?;
    print_json(&v);
    Ok(OK)
}

/// `bicraft-cli visual new DIR NAME [--display-name N] [--guid G] [--role R]... [--format F]...
/// [--overwrite]`, `bicraft-cli visual build DIR [--out F.js] [--minify] [--source-map]`,
/// `bicraft-cli visual pack DIR [--out F.pbiviz] [--minify] [--source-map]`: visual.scaffold, visual.build, visual.pack (custom visual projects, no Node);
/// `bicraft-cli visual export NAME... | --all [--out F.pbiviz|DIR]`: visual.export_bicraft_visual.
fn visual(args: &[String]) -> Result<u8, Failure> {
    let (sub, rest) = args
        .split_first()
        .ok_or_else(|| usage("visual needs new, build, pack or export"))?;
    let mut positional = Vec::new();
    let mut params = serde_json::Map::new();
    let (mut roles, mut formats) = (Vec::new(), Vec::new());
    let mut all = false;
    let mut it = rest.iter();
    while let Some(a) = it.next() {
        match (sub.as_str(), a.as_str()) {
            ("build" | "pack" | "export", "--out") => {
                params.insert("out".into(), json!(value(&mut it, "--out")?));
            }
            ("build" | "pack", "--minify") => {
                params.insert("minify".into(), json!(true));
            }
            ("build" | "pack", "--source-map") => {
                params.insert("source_map".into(), json!(true));
            }
            ("export", "--all") => all = true,
            ("new", "--display-name") => {
                params.insert("display_name".into(), json!(value(&mut it, a)?));
            }
            ("new", "--guid") => {
                params.insert("guid".into(), json!(value(&mut it, a)?));
            }
            ("new", "--author") => {
                params.insert("author".into(), json!(value(&mut it, a)?));
            }
            ("new", "--role") => roles.push(json!(value(&mut it, a)?)),
            ("new", "--format") => formats.push(json!(value(&mut it, a)?)),
            ("new", "--overwrite") => {
                params.insert("overwrite".into(), json!(true));
            }
            (_, other) if other.starts_with("--") => {
                return Err(usage(format!("unknown option `{other}`")));
            }
            (_, other) => positional.push(other),
        }
    }
    let id = match (sub.as_str(), positional.as_slice()) {
        ("new", [dir, name]) => {
            params.insert("folder".into(), json!(dir));
            params.insert("name".into(), json!(name));
            if !roles.is_empty() {
                params.insert("data_roles".into(), json!(roles));
            }
            if !formats.is_empty() {
                params.insert("format_options".into(), json!(formats));
            }
            "visual.scaffold"
        }
        ("build" | "pack", [dir]) => {
            params.insert("folder".into(), json!(dir));
            if sub == "build" {
                "visual.build"
            } else {
                "visual.pack"
            }
        }
        ("export", names) => {
            let name = match (all, names) {
                (true, []) => json!("all"),
                (false, [one]) => json!(one),
                (false, []) => {
                    return Err(usage(
                        "visual export needs a visual's NAME (bicraftSpec, bicraftHistogram, …) or --all",
                    ));
                }
                (false, several) => json!(several),
                (true, _) => return Err(usage("visual export takes NAMEs or --all, not both")),
            };
            params.insert("name".into(), name);
            params.entry("out").or_insert_with(|| json!("."));
            "visual.export_bicraft_visual"
        }
        ("new", _) => return Err(usage("visual new needs DIR and NAME")),
        ("build" | "pack", _) => return Err(usage(format!("visual {sub} needs the project's DIR"))),
        (other, _) => {
            return Err(usage(format!(
                "unknown visual command `{other}` (new, build, pack, export)"
            )));
        }
    };
    let v = Session::new()
        .execute(id, &Value::Object(params))
        .map_err(|e| (INVALID, e))?;
    print_json(&v);
    Ok(OK)
}

/// Opens `path` for `usage` / `unused`; a model is required.
fn open_model(session: &mut Session, path: &str) -> Result<(), Failure> {
    open(session, path)?;
    if session.model.is_none() {
        let why = session.model_error.as_deref().unwrap_or("no model found");
        return Err((USAGE_ERROR, format!("{path}: cannot read the model: {why}")));
    }
    Ok(())
}

/// `bicraft-cli usage PATH [OBJECT] [--kind K] [--report P]... [--no-graph]`: model.usage.
fn usage_cmd(args: &[String]) -> Result<u8, Failure> {
    let path = args.first().ok_or_else(|| usage("usage needs a PATH"))?;
    let mut params = serde_json::Map::new();
    let mut reports = Vec::new();
    let mut rest = args.get(1..).unwrap_or(&[]).iter();
    while let Some(a) = rest.next() {
        let mut value = |flag: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| usage(format!("{flag} needs a value")))
        };
        match a.as_str() {
            "--report" => reports.push(json!(value("--report")?)),
            "--kind" => {
                params.insert("kind".into(), json!(value("--kind")?));
            }
            "--no-graph" => {
                params.insert("graph".into(), json!(false));
            }
            other if other.starts_with("--") => {
                return Err(usage(format!("usage: unknown argument `{other}`")));
            }
            object if !params.contains_key("object") => {
                params.insert("object".into(), json!(object));
            }
            other => return Err(usage(format!("usage: unexpected argument `{other}`"))),
        }
    }
    if !reports.is_empty() {
        params.insert("reports".into(), Value::Array(reports));
    }
    let mut session = Session::new();
    open_model(&mut session, path)?;
    let object = params
        .get("object")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let v = session
        .execute("model.usage", &Value::Object(params))
        .map_err(|e| (USAGE_ERROR, hints::closest_name(&session, &object, e)))?;
    print_json(&v);
    Ok(OK)
}

/// `bicraft-cli unused PATH [--report P]... [--allow PATTERN]... [--remove [--object O]... [--dry-run]
/// [--force] [--save]]`: model.unused (exit 1 when something is unused), or model.remove_unused.
fn unused_cmd(args: &[String]) -> Result<u8, Failure> {
    let path = args.first().ok_or_else(|| usage("unused needs a PATH"))?;
    let (mut reports, mut allow, mut objects) = (Vec::new(), Vec::new(), Vec::new());
    let (mut remove, mut dry_run, mut force, mut save) = (false, false, false, false);
    let mut keep_metadata = true;
    let mut rest = args.get(1..).unwrap_or(&[]).iter();
    while let Some(a) = rest.next() {
        let mut value = |flag: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| usage(format!("{flag} needs a value")))
        };
        match a.as_str() {
            "--report" => reports.push(json!(value("--report")?)),
            "--allow" => allow.push(json!(value("--allow")?)),
            "--object" => objects.push(json!(value("--object")?)),
            "--remove" => remove = true,
            "--ignore-metadata" => keep_metadata = false,
            "--dry-run" => dry_run = true,
            "--force" => force = true,
            "--save" => save = true,
            other => return Err(usage(format!("unused: unknown argument `{other}`"))),
        }
    }
    if !remove && (dry_run || force || save || !objects.is_empty()) {
        return Err(usage(
            "unused: --object, --dry-run, --force and --save need --remove",
        ));
    }
    if dry_run && save {
        return Err(usage("unused: --dry-run and --save exclude each other"));
    }
    let mut params = serde_json::Map::new();
    if !reports.is_empty() {
        params.insert("reports".into(), Value::Array(reports));
    }
    if !allow.is_empty() {
        params.insert("allow".into(), Value::Array(allow));
    }
    if !keep_metadata {
        params.insert("keep_metadata".into(), json!(false));
    }
    let mut session = Session::new();
    open_model(&mut session, path)?;
    if !remove {
        let v = session
            .execute("model.unused", &Value::Object(params))
            .map_err(|e| (USAGE_ERROR, e))?;
        print_json(&v);
        let c = &v["counts"];
        let n = ["tables", "columns", "measures", "expressions"]
            .iter()
            .map(|k| c[*k].as_u64().unwrap_or(0))
            .sum::<u64>();
        return Ok(if n == 0 { OK } else { INVALID });
    }
    if !objects.is_empty() {
        params.insert("objects".into(), Value::Array(objects));
    }
    params.insert("dry_run".into(), json!(dry_run));
    params.insert("force".into(), json!(force));
    let mut v = session
        .execute("model.remove_unused", &Value::Object(params))
        .map_err(|e| (INVALID, e))?;
    if save {
        let saved = session
            .execute("file.save", &json!({}))
            .map_err(|e| (INVALID, format!("removed, but file.save failed: {e}")))?;
        v["saved"] = saved;
    }
    print_json(&v);
    Ok(OK)
}

/// Refuses a `--rule-id` no loaded rule has: a mistyped one would check nothing and pass.
fn known_rules(session: &mut Session, params: Map<String, Value>, ids: &[&str]) -> Result<(), Failure> {
    let v = session
        .execute("model.analyze", &Value::Object(params))
        .map_err(|e| (USAGE_ERROR, e))?;
    let rules = v["rules"].as_array().into_iter().flatten();
    let known: Vec<&str> = rules.filter_map(|r| r["rule_id"].as_str()).collect();
    match ids
        .iter()
        .find(|id| !known.iter().any(|k| k.eq_ignore_ascii_case(id)))
    {
        Some(id) => Err(usage(format!(
            "--rule-id: no rule `{id}` among the {} loaded{}",
            known.len(),
            cli_args::did_you_mean(id, known)
        ))),
        None => Ok(()),
    }
}

/// `bicraft-cli analyze`: exit 1 when a rule of severity error (3+) fires.
fn analyze(args: &[String]) -> Result<u8, Failure> {
    let path = args.first().ok_or_else(|| usage("analyze needs a PATH"))?;
    let mut rules = Vec::new();
    let mut ids = Vec::new();
    let mut params = serde_json::Map::new();
    let mut rest = args.get(1..).unwrap_or(&[]).iter();
    while let Some(a) = rest.next() {
        let mut value = |flag: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| usage(format!("{flag} needs a value")))
        };
        match a.as_str() {
            "--rules" => rules.push(json!(value("--rules")?)),
            "--rule-id" => ids.push(json!(value("--rule-id")?)),
            "--no-default-rules" => {
                params.insert("default_rules".into(), json!(false));
            }
            "--no-report-rules" => {
                params.insert("report_rules".into(), json!(false));
            }
            "--no-model-rules" => {
                params.insert("model_rules".into(), json!(false));
            }
            "--severity-min" => {
                let v = value("--severity-min")?;
                let v = v.parse::<u64>().map_or_else(|_| json!(v), |n| json!(n));
                params.insert("severity_min".into(), v);
            }
            "--max-findings" => {
                let v = value("--max-findings")?;
                let n = v
                    .parse::<u64>()
                    .map_err(|_| usage(format!("--max-findings: `{v}` is not a number")))?;
                params.insert("max_findings".into(), json!(n));
            }
            other => return Err(usage(format!("analyze: unknown argument `{other}`"))),
        }
    }
    if !rules.is_empty() {
        params.insert("rules".into(), Value::Array(rules));
    }
    if !ids.is_empty() {
        params.insert("rule_ids".into(), Value::Array(ids));
    }
    let mut session = Session::new();
    open(&mut session, path)?;
    if session.model.is_none() {
        let why = session.model_error.as_deref().unwrap_or("no model found");
        return Err((USAGE_ERROR, format!("{path}: cannot read the model: {why}")));
    }
    let v = session
        .execute("model.analyze", &Value::Object(params.clone()))
        .map_err(|e| (USAGE_ERROR, e))?;
    let ids = params.remove("rule_ids").unwrap_or_default();
    let ids: Vec<&str> = ids
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if v["rules"].as_array().is_none_or(|r| r.len() < ids.len()) {
        params.remove("severity_min");
        known_rules(&mut session, params, &ids)?;
    }
    print_json(&v);
    let errors = v["summary"]["errors"].as_u64().unwrap_or(0);
    Ok(if errors == 0 { OK } else { INVALID })
}

fn validate_model(args: &[String]) -> Result<u8, Failure> {
    let path = args.first().ok_or_else(|| usage("validate-model needs a PATH"))?;
    no_more(args.get(1..).unwrap_or(&[]))?;
    let mut session = Session::new();
    open(&mut session, path)?;
    let v = session
        .execute("model.validate", &json!({}))
        .map_err(|e| (USAGE_ERROR, e))?;
    print_json(&v);
    Ok(if v.get("valid") == Some(&Value::Bool(true)) {
        OK
    } else {
        INVALID
    })
}

fn validate_report(args: &[String]) -> Result<u8, Failure> {
    let path = args
        .first()
        .ok_or_else(|| usage("validate-report needs a PATH"))?;
    let mut rest = args.get(1..).unwrap_or(&[]);
    let values = rest.first().is_some_and(|a| a == "--values");
    if values {
        rest = rest.get(1..).unwrap_or(&[]);
    }
    no_more(rest)?;
    let mut session = Session::new();
    open(&mut session, path)?;
    if session.report.is_none() {
        let why = session.report_error.as_deref().unwrap_or("no report found");
        return Err((USAGE_ERROR, format!("{path}: cannot read the report: {why}")));
    }
    let v = session
        .execute("report.validate", &json!({"values": values}))
        .map_err(|e| (USAGE_ERROR, e))?;
    print_json(&v);
    Ok(if v.get("valid") == Some(&Value::Bool(true)) {
        OK
    } else {
        INVALID
    })
}

fn mcp(args: &[String]) -> Result<u8, Failure> {
    if !args.is_empty() {
        return view_cmd::mcp(args);
    }
    errln!("bicraft {}: MCP server on stdio", env!("CARGO_PKG_VERSION"));
    let stdin = std::io::BufReader::new(std::io::stdin());
    let stdout = std::io::stdout();
    bicraft_mcp::serve(stdin, stdout.lock()).map_err(|e| (USAGE_ERROR, format!("mcp: {e}")))?;
    Ok(OK)
}

/// `bicraft-cli lsp [--model PATH]`: the language server on stdio (docs/dev/lsp.md).
fn lsp(args: &[String]) -> Result<u8, Failure> {
    let mut options = bicraft_lsp::Options::default();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--model" => {
                let path = std::path::PathBuf::from(value(&mut it, "--model")?);
                bicraft_lsp::model_arg(&path).map_err(usage)?;
                options.model = Some(path);
            }
            other => return Err(usage(format!("unknown option `{other}`"))),
        }
    }
    errln!("bicraft {}: language server on stdio", env!("CARGO_PKG_VERSION"));
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let clean = bicraft_lsp::serve(stdin.lock(), stdout.lock(), options, &mut std::io::stderr())
        .map_err(|e| (USAGE_ERROR, format!("lsp: {e}")))?;
    // the protocol's exit code: 0 after shutdown, 1 when the client exits without it
    Ok(if clean { OK } else { 1 })
}

fn validate_dax_query(args: &[String]) -> Result<u8, Failure> {
    let mut query: Option<String> = None;
    let mut model = None;
    let mut it = args.iter();
    let mut set = |q: String| -> Result<(), Failure> {
        if query.replace(q).is_some() {
            return Err(usage("validate-dax-query takes one QUERY (quote it) or --file"));
        }
        Ok(())
    };
    while let Some(a) = it.next() {
        match a.as_str() {
            "--model" => model = Some(value(&mut it, "--model")?),
            "--file" => {
                let path = value(&mut it, "--file")?;
                let text = std::fs::read_to_string(path)
                    .map_err(|e| (USAGE_ERROR, files::explain(&[path], e.to_string())))?;
                set(text)?;
            }
            "--" => {
                let q = it
                    .next()
                    .ok_or_else(|| usage("validate-dax-query needs a QUERY"))?;
                set(q.clone())?;
            }
            other if other.starts_with("--") => return Err(usage(format!("unknown option `{other}`"))),
            other => set(other.to_string())?,
        }
    }
    let query = query.ok_or_else(|| usage("validate-dax-query needs a QUERY or --file PATH"))?;
    let mut session = Session::new();
    if let Some(path) = model {
        open(&mut session, path)?;
        if session.model.is_none() {
            let why = session.model_error.as_deref().unwrap_or("no model found");
            return Err((USAGE_ERROR, format!("{path}: cannot read the model: {why}")));
        }
    }
    let v = session
        .execute("dax.validate_query", &json!({"query": query}))
        .map_err(|e| (USAGE_ERROR, e))?;
    print_json(&v);
    Ok(if v.get("valid") == Some(&Value::Bool(true)) {
        OK
    } else {
        INVALID
    })
}
