//! `cargo xtask readers`: many readers at once on one workspace of `bicraft-cli serve`
//! (docs/dev/web-deployment.md, "Many readers").
//! Role: measure http session memory (cli)
//!
//! - `gen --rows N --out DIR --bin BICRAFT`: the engine bench's star schema (`Ventes` N rows) with
//!   a report of four pages and four model roles, `DIR/readers.pbix`;
//! - `run --bin BICRAFT --data FILE.pbix`: for each count of readers, a fresh server and that many
//!   readers, each on a thread: a visit opens the report and its event stream, changes page,
//!   clicks slicers, scrolls a table, exports it, and leaves; one visit in five vanishes in the
//!   middle of a request. Half the readers see every row, three in ten one region through a role,
//!   two in ten their own region through `USERPRINCIPALNAME()`.
//!
//! Timed as the reader sees it: from the click until every visual of the page shown has its data.
//! Each answer (the data of the page shown, a window of rows, an exported file) is then compared
//! with what a reader alone on a fresh server gets for the same steps under the same roles.
//! `mixed` (`readers/mixed.rs`) plays readers of several reports while editors change them.
//! `--slow DAX` runs a query in a loop beside the readers. `gen --project` saves a project, which each
//! server refreshes before its readers come. `first` times what the first reader of a server just started
//! waits for, without a role and under one. Each server has an empty home, so none finds the caches of another.

use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::deploy::client::{self, Endpoint, Response};
use crate::engine_bench::splitmix;
use crate::load::{io_class, meta, percentile, proc_cpu, proc_now, status_class};

mod mixed;

const USAGE: &str = "\
usage: cargo xtask readers gen --rows N --out DIR --bin BICRAFT [--project]
       cargo xtask readers first --bin BICRAFT --data FILE [--json OUT]
       cargo xtask readers mixed --bin BICRAFT --out DIR [--rows N] [--readers N] [--duration SECS]
                               [--think-ms MS] [--change-ms MS] [--judge-bin BICRAFT] [--json OUT]
       cargo xtask readers run --bin BICRAFT --data FILE [--readers 1,10,50]
                               [--duration SECS] [--think-ms MS] [--visits N] [--slow DAX] [--slow-reader I] [--no-roles]
                               [--no-check] [--server-arg ARG]... [--json OUT]

  --data         the readers.pbix that `gen` made, or its readers.pbip (--project), refreshed by each server
  first          what the first reader of a server just started waits for, without a role and under one
  --readers      counts of readers, a fresh server for each (default 1,10,50)
  --duration     seconds of visits per count (default 20)
  --think-ms     a reader's pause between two steps, half to one and a half times it (default 1000)
  --visits       different visits the readers play (default 8: they look at the same few things)
  --slow         a DAX query an editor runs again and again meanwhile
  --slow-reader  it is run by this reader instead (from 0; five to nine of each ten hold a role)
  --no-roles     every reader sees every row
  --no-check     do not compare the answers with a lone reader's
  --server-arg   one more argument for `bicraft-cli serve` (repeatable)

  mixed: five reports under four roles, edited and refreshed meanwhile; an answer is judged by what
  a reader alone gets, on a fresh server, from the report as it was saved at that time.
  --change-ms    pause between two changes of a report (default 3000)
  --judge-bin    the server that answers alone (default: --bin)
";

/// The role whose filter is on the rows of the sales; the first readers' alone ([`first_all`]).
const LARGE_SALES: &str = "Large sales";
const WORKSPACE: &str = "readers";
const FILE: &str = "readers.pbix";
/// The report as a project (`gen --project`), whose rows are read from the CSV files beside it.
const PROJECT: &str = "readers.pbip";
/// A step not over by then has failed.
const STEP_DEADLINE: Duration = Duration::from_secs(20);
/// A step the end of the run cut short.
const STOPPED: &str = "stopped";

pub fn cmd(args: &[String]) -> Result<(), String> {
    // the timed client is optimized code, as the engine bench's
    if cfg!(debug_assertions) && args.first().is_some_and(|a| a != "gen") {
        let mut c = crate::cargo();
        c.args(["run", "--release", "--quiet", "-p", "xtask", "--", "readers"]);
        c.args(args);
        return crate::run(c, "cargo run --release -p xtask -- readers (release client)");
    }
    match args.first().map(String::as_str) {
        Some("gen") => generate(args.get(1..).unwrap_or(&[])),
        Some("mixed") => mixed::cmd(args.get(1..).unwrap_or(&[])),
        Some("run") => run(&parse(args.get(1..).unwrap_or(&[]))?, run_all),
        Some("first") => {
            let mut o = parse(args.get(1..).unwrap_or(&[]))?;
            o.first = true;
            run(&o, first_all)
        }
        _ => Err(USAGE.into()),
    }
}

// ---------------------------------------------------------------------------------------------
// The report

fn visual(page: &str, ty: &str, at: [u32; 4], fields: &[(&str, &str)]) -> Value {
    let [x, y, w, h] = at;
    let fields: Vec<Value> = fields
        .iter()
        .map(|(role, f)| json!({"role": role, "field": f}))
        .collect();
    json!({"command": "visual.add", "params": {"page": page, "visual_type": ty, "x": x, "y": y,
           "width": w, "height": h, "fields": fields, "force": true}})
}

/// Four pages a sales report has, and roles that keep one region: named ones, and the region the
/// last character of the reader's name says.
fn report_commands() -> Vec<Value> {
    let slicer = |page: &str, y: u32, f: &str| visual(page, "slicer", [1080, y, 180, 200], &[("Values", f)]);
    let page = |name: &str| json!({"command": "page.add", "params": {"display_name": name}});
    let mut c = vec![
        page("Overview"),
        visual("Overview", "card", [20, 20, 240, 100], &[("Values", "[CA]")]),
        visual("Overview", "card", [280, 20, 240, 100], &[("Values", "[Qte]")]),
        visual(
            "Overview",
            "card",
            [540, 20, 240, 100],
            &[("Values", "[Nb clients]")],
        ),
        visual(
            "Overview",
            "clusteredColumnChart",
            [20, 140, 500, 260],
            &[("Category", "Produit[Categorie]"), ("Y", "[CA]")],
        ),
        visual(
            "Overview",
            "lineChart",
            [540, 140, 500, 260],
            &[
                ("Category", "Calendrier[AnneeMois]"),
                ("Y", "[CA]"),
                ("Y", "[CA N-1]"),
            ],
        ),
        slicer("Overview", 20, "Magasin[Region]"),
        slicer("Overview", 240, "Calendrier[Annee]"),
        page("Products"),
        visual(
            "Products",
            "tableEx",
            [20, 20, 600, 640],
            &[
                ("Values", "Produit[Produit]"),
                ("Values", "[CA]"),
                ("Values", "[Rang produit]"),
            ],
        ),
        visual(
            "Products",
            "clusteredBarChart",
            [640, 20, 420, 640],
            &[("Category", "Produit[SousCategorie]"), ("Y", "[CA]")],
        ),
        slicer("Products", 20, "Produit[Categorie]"),
        slicer("Products", 240, "Calendrier[Annee]"),
        page("Stores"),
        visual(
            "Stores",
            "tableEx",
            [20, 20, 600, 640],
            &[
                ("Values", "Magasin[Magasin]"),
                ("Values", "[CA]"),
                ("Values", "[Nb clients]"),
            ],
        ),
        visual(
            "Stores",
            "pivotTable",
            [640, 20, 420, 640],
            &[
                ("Rows", "Magasin[Region]"),
                ("Columns", "Calendrier[Annee]"),
                ("Values", "[CA]"),
            ],
        ),
        slicer("Stores", 20, "Calendrier[Annee]"),
        slicer("Stores", 240, "Produit[Categorie]"),
        page("Customers"),
        visual(
            "Customers",
            "tableEx",
            [20, 20, 600, 640],
            &[
                ("Values", "Ventes[ClientKey]"),
                ("Values", "[CA]"),
                ("Values", "[Qte]"),
            ],
        ),
        visual("Customers", "card", [640, 20, 420, 100], &[("Values", "[CA]")]),
        slicer("Customers", 20, "Magasin[Region]"),
        slicer("Customers", 240, "Calendrier[Annee]"),
        // the empty page `report.new` makes
        json!({"command": "page.remove", "params": {"page": "Page 1"}}),
    ];
    let mut role = |name: &str, table: &str, filter: &str| {
        c.push(json!({"command": "role.add", "params": {"name": name}}));
        c.push(json!({"command": "role.set_filter", "params":
            {"role": name, "table": table, "filter_expression": filter}}));
    };
    for i in 1..=3 {
        role(
            &format!("Region {i}"),
            "Magasin",
            &format!("Magasin[Region] = \"Region{i}\""),
        );
    }
    role(
        "Own region",
        "Magasin",
        "Magasin[Region] = \"Region\" & RIGHT(USERPRINCIPALNAME(), 1)",
    );
    // (a condition on each sale, where the others read a table of stores)
    role(LARGE_SALES, "Ventes", "Ventes[Quantite] >= 8");
    c
}

/// The commands that build `pbix`, this report over the engine bench's CSV files of `dir`.
pub(crate) fn report_over(dir: &Path, pbix: &Path) -> Result<Vec<Value>, String> {
    // the bench's model without its report (one page per query), then this one's
    let Value::Array(mut list) = crate::engine_bench::build_commands(dir, pbix) else {
        return Err("no build commands".into());
    };
    let save = list.pop().ok_or("no build commands")?;
    let report = |c: &Value| c.get("command").and_then(Value::as_str) == Some("report.new");
    let end = list.iter().position(report).map_or(list.len(), |i| i + 1);
    list.truncate(end);
    list.extend(report_commands());
    list.push(save);
    Ok(list)
}

fn generate(args: &[String]) -> Result<(), String> {
    let flag = |name: &str| {
        let i = args.iter().position(|a| a == name)?;
        args.get(i + 1)
    };
    let (Some(rows), Some(out), Some(bin)) = (flag("--rows"), flag("--out"), flag("--bin")) else {
        return Err(USAGE.into());
    };
    let gen_args = ["gen", "--rows", rows, "--out", out].map(str::to_owned);
    crate::engine_bench::cmd(&gen_args)?;
    let out = crate::engine_bench::plain_dir(Path::new(out))?;
    let project = args.iter().any(|a| a == "--project");
    let pbix = out.join(if project { PROJECT } else { FILE });
    let commands = report_over(&out, &pbix)?;
    let file = out.join("readers.json");
    std::fs::write(&file, Value::Array(commands).to_string())
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let mut c = Command::new(bin);
    c.args(["run", "--file"]).arg(&file).stdout(Stdio::null());
    crate::run(c, "bicraft-cli run (the readers' report)")?;
    eprintln!("readers: {}", pbix.display());
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// The options

struct Opts {
    bin: PathBuf,
    data: PathBuf,
    readers: Vec<usize>,
    duration: Duration,
    think: Duration,
    visits: usize,
    slow: Option<String>,
    slow_reader: Option<usize>,
    roles: bool,
    /// Of the first readers: one of them holds [`LARGE_SALES`].
    first: bool,
    check: bool,
    server_args: Vec<String>,
    json: Option<PathBuf>,
}

fn parse(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        bin: PathBuf::new(),
        data: PathBuf::new(),
        readers: vec![1, 10, 50],
        duration: Duration::from_secs(20),
        think: Duration::from_millis(1000),
        visits: 8,
        slow: None,
        slow_reader: None,
        roles: true,
        first: false,
        check: true,
        server_args: Vec::new(),
        json: None,
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_owned())),
            _ => (a.as_str(), None),
        };
        let mut val = || {
            let next = inline.clone().or_else(|| it.next().cloned());
            next.ok_or_else(|| format!("{flag} needs a value\n\n{USAGE}"))
        };
        let number = |v: String| v.parse::<u64>().map_err(|_| format!("{flag}: not a number: {v}"));
        match flag {
            "--bin" => o.bin = PathBuf::from(val()?),
            "--data" => o.data = PathBuf::from(val()?),
            "--readers" => {
                o.readers = val()?
                    .split(',')
                    .map(|n| n.trim().parse::<usize>().ok().filter(|n| (1..=1000).contains(n)))
                    .collect::<Option<_>>()
                    .ok_or("--readers: numbers from 1 to 1000, comma-separated")?;
            }
            "--duration" => o.duration = Duration::from_secs(number(val()?)?.max(1)),
            "--think-ms" => o.think = Duration::from_millis(number(val()?)?),
            "--visits" => {
                let n = usize::try_from(number(val()?)?).ok().filter(|n| *n > 0);
                o.visits = n.ok_or("--visits: at least 1")?;
            }
            "--slow" => o.slow = Some(val()?),
            "--slow-reader" => {
                let i = usize::try_from(number(val()?)?);
                o.slow_reader = Some(i.map_err(|e| e.to_string())?);
            }
            "--no-roles" => o.roles = false,
            "--no-check" => o.check = false,
            "--server-arg" => o.server_args.push(val()?),
            "--json" => o.json = Some(PathBuf::from(val()?)),
            _ => return Err(format!("unknown argument `{a}`\n\n{USAGE}")),
        }
    }
    let fewest = o.readers.iter().min().copied().unwrap_or(0);
    if o.slow_reader.is_some_and(|i| i >= fewest) {
        return Err(format!("--slow-reader: no such reader\n\n{USAGE}"));
    }
    if !o.bin.is_file() || !o.data.is_file() {
        return Err(format!("--bin and --data must name files\n\n{USAGE}"));
    }
    Ok(o)
}

// ---------------------------------------------------------------------------------------------
// The server

struct Server {
    child: Child,
    owner: Endpoint,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Who a reader is: the roles it reads through decide its answers, so do the names of the readers
/// held to their own region.
fn identity(o: &Opts, i: usize) -> (String, Option<&'static str>) {
    match i % 10 {
        6 if o.first => (format!("large-{i}"), Some(LARGE_SALES)),
        5..=7 if o.roles => {
            let role = ["Region 1", "Region 2", "Region 3"][i % 10 - 5];
            (format!("fixed-{i}"), Some(role))
        }
        8 | 9 if o.roles => (format!("own-{i}-r{}", 1 + i / 10 % 8), Some("Own region")),
        _ => (format!("plain-{i}"), None),
    }
}

/// Whose answers `i`'s are: the same class, the same steps, the same answers.
fn class(o: &Opts, i: usize) -> String {
    match identity(o, i) {
        (_, None) => "every row".into(),
        (name, Some("Own region")) => format!("own region {}", name.rsplit('r').next().unwrap_or_default()),
        (_, Some(role)) => role.into(),
    }
}

/// The tokens of the owner and of `n` readers: (name, token), and the tokens file.
fn tokens(
    bin: &Path,
    readers: impl Iterator<Item = String>,
    scratch: &Path,
) -> Result<(Vec<String>, PathBuf), String> {
    let names = std::iter::once("owner".to_owned()).chain(readers);
    let (mut secrets, mut entries) = (Vec::new(), Vec::new());
    for name in names {
        let out = Command::new(bin)
            .args(["serve", "token", "create", "--name", &name])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("{}: {e}", bin.display()))?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let part = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(str::to_owned);
        let (Some(token), Some(entry)) = (part("token: "), part("entry: ")) else {
            return Err(format!(
                "serve token create: {}",
                String::from_utf8_lossy(&out.stderr)
            ));
        };
        secrets.push(token);
        entries.push(serde_json::from_str::<Value>(&entry).map_err(|e| e.to_string())?);
    }
    let file = scratch.join("tokens.json");
    std::fs::write(&file, json!({"tokens": entries}).to_string())
        .map_err(|e| format!("{}: {e}", file.display()))?;
    Ok((secrets, file))
}

fn start(o: &Opts, root: &Path, file: &Path, secrets: &[String], n: usize) -> Result<Server, String> {
    let mut c = Command::new(&o.bin);
    c.args(["serve", "--listen", "127.0.0.1:0", "--root"])
        .arg(root)
        .arg("--api-tokens")
        .arg(file)
        .args(["--grant", &format!("token:owner={WORKSPACE}")]);
    for i in 0..n {
        let grant = match identity(o, i) {
            (name, None) => format!("token:{name}={WORKSPACE}"),
            (name, Some(role)) => format!("token:{name}={WORKSPACE}:{role}"),
        };
        c.args(["--reader-grant", &grant]);
    }
    c.args(&o.server_args);
    empty_home(&mut c, root)?;
    let server = spawn(c, secrets, WORKSPACE)?;
    let run = |command: &str, params: Value| {
        let args = json!({"command": command, "params": params});
        let r = client::call(&server.owner, "run_command", args, false)?;
        if r.get("isError") == Some(&Value::Bool(true)) {
            return Err(format!("{command}: {}", client::tool_text(&r)));
        }
        Ok(())
    };
    if is_project(o) {
        run("file.open", json!({"path": PROJECT, "data_root": "."}))?;
        run("model.refresh", json!({"data_root": "."}))?;
    } else {
        run("file.open", json!({"path": FILE}))?;
    }
    Ok(server)
}

fn is_project(o: &Opts) -> bool {
    o.data.extension().is_some_and(|e| e == "pbip")
}

/// Gives the server of `c` a home of its own beside `root`: a server keeps sums in its user's cache folder, which the
/// next one would find there.
fn empty_home(c: &mut Command, root: &Path) -> Result<(), String> {
    static HOMES: AtomicU64 = AtomicU64::new(0);
    let home = root.with_file_name(format!("home-{}", HOMES.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&home).map_err(|e| format!("{}: {e}", home.display()))?;
    for name in ["HOME", "USERPROFILE", "LOCALAPPDATA", "XDG_CACHE_HOME"] {
        c.env(name, &home);
    }
    Ok(())
}

/// Starts the server `c` says, without this process' own settings; its owner on `workspace`.
fn spawn(mut c: Command, secrets: &[String], workspace: &str) -> Result<Server, String> {
    c.stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let program = c.get_program().to_string_lossy().into_owned();
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("BICRAFT_") {
            c.env_remove(k);
        }
    }
    let mut child = c.spawn().map_err(|e| format!("{program}: {e}"))?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            match line.split_once("http://") {
                Some((_, rest)) => {
                    let _ = tx.send(rest.split('/').next().unwrap_or_default().to_owned());
                }
                None => eprintln!("server: {line}"),
            }
        }
    });
    let host = rx
        .recv_timeout(Duration::from_secs(30))
        .map_err(|_| "bicraft-cli serve printed no endpoint".to_owned())?;
    let owner = Endpoint {
        addr: host.parse().map_err(|e| format!("{host}: {e}"))?,
        host,
        token: secrets.first().cloned().unwrap_or_default(),
        workspace: workspace.into(),
    };
    Ok(Server { child, owner })
}

// ---------------------------------------------------------------------------------------------
// A visit

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Open,
    Page,
    Filter,
    Scroll,
    Export,
}

/// One step after the opening.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// The page's tab.
    Page(usize),
    /// An item of one of the page's slicers.
    Filter(usize, usize),
    /// The rows of the page's table from this one.
    Scroll(usize),
    /// The page's table as CSV.
    Export,
}

impl Step {
    fn kind(self) -> Kind {
        match self {
            Step::Page(_) => Kind::Page,
            Step::Filter(..) => Kind::Filter,
            Step::Scroll(_) => Kind::Scroll,
            Step::Export => Kind::Export,
        }
    }
}

/// The steps of visit `k`, past the eighth with selections of its own.
fn script(k: usize) -> Vec<Step> {
    let mut steps = vec![
        Step::Page(1 + k % 3),
        Step::Filter(k % 2, k % 5),
        Step::Filter(1 - k % 2, k / 8 % 10),
        Step::Filter(k % 2, (k + 2) % 5),
        Step::Scroll(40 * (1 + k % 4)),
        Step::Page((k + 2) % 4),
        Step::Filter(1, k % 3),
    ];
    if k.is_multiple_of(2) {
        steps.insert(5, Step::Export);
    }
    steps
}

/// The hash of each answer, by class of reader, visit and step (0: the opening).
type Answers = HashMap<(String, usize, usize), u64>;

fn hash(bytes: &[u8]) -> u64 {
    let mut h = DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

#[derive(Default)]
struct Seen {
    samples: Vec<(Kind, u64)>,
    /// Refused requests, tried again (by reason), and steps that failed.
    refused: BTreeMap<String, u64>,
    failed: BTreeMap<String, u64>,
    answers: Vec<((String, usize, usize), u64)>,
    /// When each of `answers` was asked and received.
    when: Vec<(Instant, Instant)>,
    /// What the reader had clicked since the opening, that answer's own click the last.
    clicks: Vec<Vec<Arc<str>>>,
    /// Names of regions the reader's role hides, with what was asked.
    leaked: Vec<String>,
    visits: u64,
    vanished: u64,
}

struct Reader<'a> {
    ep: Endpoint,
    class: String,
    seen: Seen,
    stop: &'a AtomicBool,
    streams: &'a AtomicU64,
    think: Duration,
    /// Moves the pauses.
    rng: u64,
    /// The regions the reader's role keeps; `None`: every one, or not looked at.
    regions: Option<Vec<String>>,
    /// The clicks of the visit so far.
    path: Vec<Arc<str>>,
}

struct View {
    vid: String,
    token: String,
}

/// The page shown, from a snapshot whose data is all there.
struct Shown {
    pages: Vec<String>,
    page: String,
    slicers: Vec<(String, Vec<Value>)>,
    table: Option<String>,
    answer: u64,
    /// The other pages, or the checks, are still to come: the event stream asks for them.
    rest: bool,
}

impl Reader<'_> {
    fn pause(&mut self) {
        self.rng = splitmix(self.rng);
        let think = u64::try_from(self.think.as_millis()).unwrap_or(1000);
        let end = Instant::now() + Duration::from_millis(think / 2 + self.rng % think.max(1));
        while Instant::now() < end && !self.stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Notes a region that `r` names and the reader's role hides.
    fn look_for_hidden(&mut self, method: &str, path: &str, r: &Response) {
        let Some(own) = &self.regions else { return };
        let text = String::from_utf8_lossy(&r.body);
        let mut named = text.split("Region").skip(1).filter_map(|rest| {
            let digit = rest.chars().next().filter(char::is_ascii_digit)?;
            Some(format!("Region{digit}"))
        });
        let hidden = named.find(|x| !own.contains(x));
        if let Some(region) = hidden {
            self.seen
                .leaked
                .push(format!("{} {method} {path} ({}): {region}", self.class, r.status));
        }
    }

    /// A request, sent again while the server says to come back later.
    fn send(&mut self, method: &str, path: &str, token: &str, body: &str) -> Result<Response, String> {
        let end = Instant::now() + STEP_DEADLINE;
        let path = format!("/w/{}/view/{path}", self.ep.workspace);
        let mut headers = vec![("X-Bicraft-Token", token)];
        if method == "POST" {
            headers.push(("Content-Type", "application/json"));
        }
        loop {
            let answered = match client::request(&self.ep, method, &path, &headers, body.as_bytes(), true) {
                Ok(r) => {
                    self.look_for_hidden(method, &path, &r);
                    Ok(r)
                }
                Err(e) => Err(e),
            };
            let (why, wait) = match answered {
                Ok(r) if r.status == 200 => return Ok(r),
                Ok(r) if matches!(r.status, 429 | 503) => {
                    let secs = r.header("retry-after").and_then(|v| v.parse::<u64>().ok());
                    let body = r.text();
                    let why = if r.status == 503 && !body.starts_with("busy") {
                        format!("503 {}", body.chars().take(100).collect::<String>())
                    } else {
                        status_class(&r)
                    };
                    (why, Duration::from_secs(secs.unwrap_or(1).min(2)))
                }
                Ok(r) => return Err(format!("{} {}", status_class(&r), r.text())),
                // refused before the body was read
                Err(e) => (io_class(&e), Duration::from_millis(500)),
            };
            *self.seen.refused.entry(why.clone()).or_default() += 1;
            if self.stop.load(Ordering::Relaxed) {
                return Err(STOPPED.into());
            }
            if Instant::now() + wait > end {
                return Err(format!("gave up: {why}"));
            }
            std::thread::sleep(wait);
        }
    }

    /// Asks for the snapshot until every visual of the page shown has its data.
    fn shown(&mut self, v: &View) -> Result<Shown, String> {
        let end = Instant::now() + STEP_DEADLINE;
        loop {
            let r = self.send("GET", &format!("api/state?v={}", v.vid), &v.token, "")?;
            let snap: Value = serde_json::from_slice(&r.body).map_err(|e| format!("state: {e}"))?;
            if let Some(s) = shown(&snap) {
                return Ok(s);
            }
            if self.stop.load(Ordering::Relaxed) {
                return Err(STOPPED.into());
            }
            if Instant::now() > end {
                return Err("a visual never had its data".into());
            }
            // what the event stream's next event would ask
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Asks for what the last snapshot left to a later one, as a browser does while its reader looks at
    /// the page.
    fn settle(&mut self, v: &View, mut s: Shown) -> Result<Shown, String> {
        while s.rest && !self.stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            s = self.shown(v)?;
        }
        Ok(s)
    }

    fn act(&mut self, v: &View, body: &Value) -> Result<Value, String> {
        let r = self.send(
            "POST",
            &format!("api/interact?v={}", v.vid),
            &v.token,
            &body.to_string(),
        )?;
        let mut a: Value = serde_json::from_slice(&r.body).map_err(|e| e.to_string())?;
        Ok(a.get_mut("result").map(Value::take).unwrap_or_default())
    }

    fn open(&mut self) -> Result<(View, Shown), String> {
        let html = self.send("GET", "?ui=html", "", "")?.text();
        let (Some(vid), Some(token)) = (
            meta(&html, "bicraft-view-id"),
            meta(&html, "bicraft-interact-token"),
        ) else {
            return Err("a page without a view".into());
        };
        let v = View { vid, token };
        let s = self.shown(&v)?;
        Ok((v, s))
    }

    /// Runs `step`; the page then shown, when it changed, and the answer's hash.
    fn step(&mut self, v: &View, s: &Shown, step: Step) -> Result<(Option<Shown>, u64), String> {
        let table = s.table.as_deref().unwrap_or_default();
        let body = match step {
            Step::Page(p) => json!({"action": "page", "page": s.pages.get(p)}),
            Step::Filter(i, k) => {
                let (visual, values) = s.slicers.get(i).ok_or("no such slicer")?;
                let value = values.get(k % values.len().max(1));
                json!({"action": "slicer_toggle", "page": s.page, "visual": visual, "value": value})
            }
            Step::Scroll(offset) => {
                json!({"action": "rows", "page": s.page, "visual": table, "offset": offset, "limit": 100})
            }
            Step::Export => json!({"action": "export_data", "page": s.page, "visual": table}),
        };
        self.path.push(body.to_string().into());
        self.click(v, &body)
    }

    /// Sends one click; the page then shown, when it changed, and the answer's hash.
    fn click(&mut self, v: &View, body: &Value) -> Result<(Option<Shown>, u64), String> {
        let a = self.act(v, body)?;
        match body.get("action").and_then(Value::as_str) {
            Some("rows") => {
                let rows = a.pointer("/rows/data").ok_or("no rows")?;
                Ok((None, hash(rows.to_string().as_bytes())))
            }
            Some("export_data") => {
                let url = a.get("download").and_then(Value::as_str).ok_or("no download")?;
                let id = url.rsplit('/').next().unwrap_or_default();
                let id = id.split('?').next().unwrap_or_default();
                let r = self.send("GET", &format!("api/download/{id}?v={}", v.vid), &v.token, "")?;
                Ok((None, hash(&r.body)))
            }
            _ => {
                let s = self.shown(v)?;
                let h = s.answer;
                Ok((Some(s), h))
            }
        }
    }

    /// One visit; `vanish`: the reader is gone in the middle of its first filter.
    fn visit(&mut self, k: usize, vanish: bool) -> Result<(), String> {
        let t = Instant::now();
        self.path.clear();
        let (v, mut s) = self.open()?;
        self.sample(Kind::Open, t, k, 0, s.answer);
        let stream = Stream::open(&self.ep, &v, self.streams);
        s = self.settle(&v, s)?;
        for (i, step) in script(k).into_iter().enumerate() {
            self.pause();
            if self.stop.load(Ordering::Relaxed) {
                break;
            }
            if vanish && matches!(step, Step::Filter(..)) {
                if let (Some((visual, values)), Step::Filter(_, x)) = (s.slicers.first(), step) {
                    let value = values.get(x % values.len().max(1));
                    self.act(
                        &v,
                        &json!({"action": "slicer_toggle", "page": s.page, "visual": visual, "value": value}),
                    )?;
                }
                let path = format!("/w/{}/view/api/state?v={}", self.ep.workspace, v.vid);
                let head = client::head(&self.ep, "GET", &path, &[], 0, true);
                let mut c = client::connect(self.ep.addr)?;
                c.write_all(format!("{head}\r\n").as_bytes())
                    .map_err(|e| e.to_string())?;
                std::thread::sleep(Duration::from_millis(30));
                let _ = c.shutdown(Shutdown::Both);
                self.seen.vanished += 1;
                return Ok(());
            }
            let t = Instant::now();
            let (next, answer) = self
                .step(&v, &s, step)
                .map_err(|e| format!("{:?}: {e}", step.kind()))?;
            self.sample(step.kind(), t, k, i + 1, answer);
            if let Some(next) = next {
                s = self.settle(&v, next)?;
            }
        }
        drop(stream);
        self.send("POST", &format!("api/close?v={}", v.vid), &v.token, "{}")
            .map(|_| ())
    }

    fn sample(&mut self, kind: Kind, since: Instant, script: usize, step: usize, answer: u64) {
        let micros = u64::try_from(since.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.seen.samples.push((kind, micros));
        self.seen.when.push((since, Instant::now()));
        self.seen.clicks.push(self.path.clone());
        self.seen
            .answers
            .push(((self.class.clone(), script, step), answer));
    }
}

/// The page shown by `snap`, `None` while one of its visuals waits for its data.
fn shown(snap: &Value) -> Option<Shown> {
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    let pages = snap.pointer("/report/pages")?.as_array()?;
    let active = snap.pointer("/report/active_page")?.as_str()?;
    let page = pages.iter().find(|p| text(p, "name") == active)?;
    let (mut slicers, mut table, mut h) = (Vec::new(), None, DefaultHasher::new());
    for v in page.get("visuals")?.as_array()? {
        let data = v.get("data").filter(|d| !d.is_null())?;
        data.to_string().hash(&mut h);
        let (name, ty) = (text(v, "name"), text(v, "type"));
        if ty == "slicer" {
            let rows = data.get("rows").and_then(Value::as_array);
            let values = rows
                .into_iter()
                .flatten()
                .filter_map(|r| r.get(0).cloned())
                .collect();
            slicers.push((name, values));
        } else if ty == "tableEx" {
            table = Some(name);
        }
    }
    Some(Shown {
        pages: pages.iter().map(|p| text(p, "name")).collect(),
        page: active.to_owned(),
        slicers,
        table,
        answer: h.finish(),
        rest: snap.pointer("/validation/pending") == Some(&Value::Bool(true))
            || pages.iter().any(|p| !settled(p)),
    })
}

/// Whether every visual of `page` with fields has its data.
fn settled(page: &Value) -> bool {
    let visuals = page.get("visuals").and_then(Value::as_array);
    visuals.into_iter().flatten().all(|v| {
        let fields = v.get("fields").and_then(Value::as_array);
        fields.is_none_or(Vec::is_empty) || v.get("data").is_some_and(|d| !d.is_null())
    })
}

/// A page's event stream, held open as a browser holds it, and asked for again when refused.
struct Stream {
    gone: Arc<AtomicBool>,
    socket: Arc<Mutex<Option<TcpStream>>>,
}

impl Stream {
    fn open(ep: &Endpoint, v: &View, refused: &AtomicU64) -> Stream {
        let (gone, socket) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
        let path = format!("/w/{}/view/api/events?v={}", ep.workspace, v.vid);
        let head = client::head(ep, "GET", &path, &[], 0, true);
        // the first try on this thread, so a refusal is counted at once
        let first = connect_stream(ep, &head);
        if first.is_none() {
            refused.fetch_add(1, Ordering::Relaxed);
        }
        let (g, k, ep) = (Arc::clone(&gone), Arc::clone(&socket), ep.clone());
        std::thread::spawn(move || {
            let mut next = first;
            while !g.load(Ordering::Relaxed) {
                let Some(mut c) = next.take() else {
                    std::thread::sleep(Duration::from_millis(1000));
                    next = connect_stream(&ep, &head);
                    continue;
                };
                *k.lock().unwrap_or_else(|e| e.into_inner()) = c.try_clone().ok();
                let mut buf = [0u8; 4096];
                while !g.load(Ordering::Relaxed) && c.read(&mut buf).is_ok_and(|n| n > 0) {}
            }
        });
        Stream { gone, socket }
    }
}

/// The stream once its head says 200.
fn connect_stream(ep: &Endpoint, head: &str) -> Option<TcpStream> {
    let mut c = client::connect(ep.addr).ok()?;
    c.write_all(format!("{head}\r\n").as_bytes()).ok()?;
    let mut buf = [0u8; 64];
    let n = c.read(&mut buf).ok()?;
    buf.get(..n)?.starts_with(b"HTTP/1.1 200").then_some(c)
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
        if let Some(s) = self.socket.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = s.shutdown(Shutdown::Both);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// A count of readers

fn reader<'a>(
    o: &Opts,
    s: &Server,
    secrets: &[String],
    i: usize,
    stop: &'a AtomicBool,
    streams: &'a AtomicU64,
) -> Reader<'a> {
    Reader {
        ep: Endpoint {
            token: secrets.get(i + 1).cloned().unwrap_or_default(),
            ..s.owner.clone()
        },
        class: class(o, i),
        seen: Seen::default(),
        stop,
        streams,
        think: o.think,
        rng: splitmix(i as u64),
        regions: None,
        path: Vec::new(),
    }
}

fn tier(o: &Opts, n: usize, root: &Path, secrets: &[String], file: &Path) -> Result<(Value, Seen), String> {
    let server = start(o, root, file, secrets, n)?;
    let pid = server.child.id();
    let (stop, done, streams) = (AtomicBool::new(false), AtomicBool::new(false), AtomicU64::new(0));
    // the report read once by an editor: what the server holds without a reader
    let alone = Endpoint {
        ..server.owner.clone()
    };
    let mut first = Reader {
        ep: alone,
        class: String::new(),
        ..reader(o, &server, secrets, 0, &stop, &streams)
    };
    let (v, _) = first.open()?;
    first.send("POST", &format!("api/close?v={}", v.vid), &v.token, "{}")?;
    let before = proc_now(pid).map_or(0.0, |x| x.0);
    let peak = Mutex::new((before, 0u64));
    let cpu = proc_cpu(&pid.to_string());
    let t0 = Instant::now();
    let (all, slow) = std::thread::scope(|sc| {
        sc.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                if let Some((rss, threads)) = proc_now(pid) {
                    let mut p = peak.lock().unwrap_or_else(|e| e.into_inner());
                    *p = (p.0.max(rss), p.1.max(threads));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
        let slow = o.slow.as_ref().map(|q| {
            let ep = match o.slow_reader {
                Some(i) => reader(o, &server, secrets, i, &stop, &streams).ep,
                None => server.owner.clone(),
            };
            let stop = &stop;
            sc.spawn(move || {
                let mut took = Vec::new();
                while !stop.load(Ordering::Relaxed) {
                    let t = Instant::now();
                    let args = json!({"query": q, "timeout_ms": 120_000});
                    match client::call(&ep, "evaluate_dax_query", args, false) {
                        Ok(r) if r.get("isError") != Some(&Value::Bool(true)) => {
                            took.push(t.elapsed().as_secs_f64());
                        }
                        Ok(r) => {
                            eprintln!("slow query: {r}");
                            break;
                        }
                        Err(e) => {
                            eprintln!("slow query: {e}");
                            break;
                        }
                    }
                }
                took
            })
        });
        let readers: Vec<_> = (0..n)
            .map(|i| {
                let mut r = reader(o, &server, secrets, i, &stop, &streams);
                sc.spawn(move || {
                    r.pause();
                    let mut k = i;
                    while !r.stop.load(Ordering::Relaxed) {
                        r.seen.visits += 1;
                        if let Err(e) = r.visit(k % o.visits, k % 5 == 4)
                            && !e.contains(STOPPED)
                        {
                            let why = e.chars().take(120).collect();
                            *r.seen.failed.entry(why).or_default() += 1;
                        }
                        k += 1;
                    }
                    r.seen
                })
            })
            .collect();
        std::thread::sleep(o.duration);
        stop.store(true, Ordering::Relaxed);
        let mut all = Seen::default();
        for r in readers {
            let Ok(x) = r.join() else { continue };
            all.samples.extend(x.samples);
            all.answers.extend(x.answers);
            all.visits += x.visits;
            all.vanished += x.vanished;
            for (to, from) in [(&mut all.refused, x.refused), (&mut all.failed, x.failed)] {
                for (why, k) in from {
                    *to.entry(why).or_default() += k;
                }
            }
        }
        done.store(true, Ordering::Relaxed);
        (all, slow.and_then(|h| h.join().ok()).unwrap_or_default())
    });
    let secs = t0.elapsed().as_secs_f64();
    let cores = proc_cpu(&pid.to_string()).zip(cpu).map(|(b, a)| (b - a) / secs);
    // (a server gives back what its readers freed once nobody has asked for a second)
    std::thread::sleep(Duration::from_secs(3));
    let after = proc_now(pid).map_or(0.0, |x| x.0);
    // what the session keeps once they left
    let held = client::call(
        &server.owner,
        "run_command",
        json!({"command": "dax.memory"}),
        false,
    )?;
    let (peak, threads) = *peak.lock().unwrap_or_else(|e| e.into_inner());
    let mut kinds = BTreeMap::<Kind, Vec<u64>>::new();
    for (k, micros) in &all.samples {
        kinds.entry(*k).or_default().push(*micros);
    }
    let row = |name: String, mut lat: Vec<u64>| {
        lat.sort_unstable();
        json!({"kind": name, "steps": lat.len(), "p50_ms": percentile(&lat, 50.0),
               "p95_ms": percentile(&lat, 95.0), "max_ms": percentile(&lat, 100.0)})
    };
    let every: Vec<u64> = all.samples.iter().map(|x| x.1).collect();
    let mut table = vec![row("all".into(), every)];
    table.extend(
        kinds
            .into_iter()
            .map(|(k, l)| row(format!("{k:?}").to_lowercase(), l)),
    );
    let report = json!({
        "readers": n, "seconds": secs, "visits": all.visits, "vanished": all.vanished,
        "steps": table, "refused": all.refused, "failed": all.failed,
        "streams_refused": streams.load(Ordering::Relaxed),
        "memory_mib": {"open": before, "peak": peak, "after": after,
                       "per_reader": (peak - before) / n as f64},
        "threads": threads, "server_cores": cores, "slow_s": slow,
        "held": held.get("structuredContent"),
    });
    Ok((report, all))
}

fn print(r: &Value) {
    let f = |p: &str| r.pointer(p).and_then(Value::as_f64).unwrap_or(0.0);
    println!(
        "readers {:>3}: {} visits ({} vanished), memory {:.0} -> peak {:.0} MiB ({:.1} a reader), then {:.0}; threads {}, server cores {:.2}",
        f("/readers"),
        f("/visits"),
        f("/vanished"),
        f("/memory_mib/open"),
        f("/memory_mib/peak"),
        f("/memory_mib/per_reader"),
        f("/memory_mib/after"),
        f("/threads"),
        f("/server_cores"),
    );
    for k in r.get("steps").and_then(Value::as_array).into_iter().flatten() {
        let g = |n: &str| k.get(n).and_then(Value::as_f64).unwrap_or(0.0);
        println!(
            "    {:<7} {:>5}  p50 {:>8.1}  p95 {:>8.1}  max {:>8.1} ms",
            k.get("kind").and_then(Value::as_str).unwrap_or("?"),
            g("steps"),
            g("p50_ms"),
            g("p95_ms"),
            g("max_ms")
        );
    }
    for k in ["refused", "failed", "streams_refused", "slow_s", "answers"] {
        let v = r.get(k).cloned().unwrap_or_default();
        if !matches!(v.to_string().as_str(), "{}" | "0" | "[]" | "null") {
            println!("    {k}: {v}");
        }
    }
}

/// Plays the visits `seen` took again, by a reader alone on a fresh server; the steps whose
/// answers differ.
fn check(
    o: &Opts,
    n: usize,
    root: &Path,
    secrets: &[String],
    file: &Path,
    seen: &[Seen],
) -> Result<Value, String> {
    let server = start(o, root, file, secrets, n)?;
    let (stop, streams) = (AtomicBool::new(false), AtomicU64::new(0));
    let mut alone = Answers::new();
    let mut wanted: Vec<(String, usize)> = seen
        .iter()
        .flat_map(|s| s.answers.iter().map(|((c, k, _), _)| (c.clone(), *k)))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    for (c, k) in &wanted {
        let i = (0..n).find(|i| class(o, *i) == *c).ok_or("no such reader")?;
        let mut r = reader(o, &server, secrets, i, &stop, &streams);
        r.think = Duration::ZERO;
        r.visit(*k, false)
            .map_err(|e| format!("a reader alone: {c}, visit {k}: {e}"))?;
        alone.extend(r.seen.answers);
    }
    let (mut same, mut different) = (0u64, BTreeMap::<String, u64>::new());
    for (key, answer) in seen.iter().flat_map(|s| &s.answers) {
        if alone.get(key) == Some(answer) {
            same += 1;
        } else {
            let (c, k, i) = key;
            *different.entry(format!("{c}, visit {k}, step {i}")).or_default() += 1;
        }
    }
    Ok(json!({"same_as_alone": same, "different": different}))
}

fn run(o: &Opts, what: fn(&Opts, &Path) -> Result<(), String>) -> Result<(), String> {
    let scratch =
        bicraft_env::scratch::Scratch::new("readers").map_err(|e| format!("a temporary folder: {e}"))?;
    what(o, scratch.path())
}

/// The root the servers read, the report in its workspace.
fn root_of(o: &Opts, scratch: &Path) -> Result<PathBuf, String> {
    let root = scratch.join("root");
    let ws = root.join(WORKSPACE);
    std::fs::create_dir_all(&ws).map_err(|e| format!("{}: {e}", ws.display()))?;
    if is_project(o) {
        // the project, and the CSV files it reads
        let from = o.data.parent().ok_or("--data without a folder")?;
        // (written with the folder the rows were read from, as `gen` was given it)
        let from = crate::engine_bench::plain_dir(from)?;
        copy_folder(&from, &ws, &[from.as_path(), &ws], 0)?;
    } else {
        link(&o.data, &ws.join(FILE))?;
    }
    Ok(root)
}

/// A second name for `from`, or a copy on another disk: it is read only.
fn link(from: &Path, to: &Path) -> Result<(), String> {
    std::fs::hard_link(from, to)
        .or_else(|_| std::fs::copy(from, to).map(|_| ()))
        .map_err(|e| format!("{}: {e}", from.display()))
}

/// Copies `from` into `to`, its CSV files linked; its tables read from the second folder of `read` in place of the first.
fn copy_folder(from: &Path, to: &Path, read: &[&Path; 2], depth: usize) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", from.display());
    if depth > 16 {
        return Err(format!("{}: folders too deep", from.display()));
    }
    std::fs::create_dir_all(to).map_err(err)?;
    for entry in std::fs::read_dir(from).map_err(err)? {
        let entry = entry.map_err(err)?;
        let (path, to) = (entry.path(), to.join(entry.file_name()));
        if path.is_dir() {
            copy_folder(&path, &to, read, depth + 1)?;
        } else if path.extension().is_some_and(|e| e == "csv") {
            link(&path, &to)?;
        } else if path.extension().is_some_and(|e| e == "tmdl") {
            let [was, now] = read.map(|p| p.display().to_string());
            let text = std::fs::read_to_string(&path).map_err(err)?;
            std::fs::write(&to, text.replace(&was, &now)).map_err(err)?;
        } else {
            std::fs::copy(&path, &to).map_err(err)?;
        }
    }
    Ok(())
}

/// What the first reader of a server just started waits for: a question, then the report opened, each on a
/// server of its own, without a role, under one that keeps a region, and under one that keeps the large sales.
fn first_all(o: &Opts, scratch: &Path) -> Result<(), String> {
    const QUESTION: &str = "EVALUATE SUMMARIZECOLUMNS(Produit[Categorie], \"CA\", [CA])";
    let root = root_of(o, scratch)?;
    // the readers `identity` gives no role, then `Region 1`, then the role on the sales
    let (plain, held, large) = (0, 5, 6);
    let (secrets, file) = tokens(&o.bin, (0..=large).map(|i| identity(o, i).0), scratch)?;
    let (stop, streams) = (AtomicBool::new(false), AtomicU64::new(0));
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1000.0;
    let mut out = Vec::new();
    for i in [plain, held, large] {
        let server = start(o, &root, &file, &secrets, large + 1)?;
        let r = reader(o, &server, &secrets, i, &stop, &streams);
        let mut asked = Vec::new();
        for _ in 0..2 {
            let t = Instant::now();
            let got = client::call(&r.ep, "evaluate_dax_query", json!({"query": QUESTION}), false)?;
            asked.push(ms(t));
            if got.get("isError") == Some(&Value::Bool(true)) {
                return Err(format!("the first question: {}", client::tool_text(&got)));
            }
        }
        drop(server);
        let server = start(o, &root, &file, &secrets, large + 1)?;
        let mut r = reader(o, &server, &secrets, i, &stop, &streams);
        let t = Instant::now();
        r.open()?;
        let opened = ms(t);
        println!(
            "{:<10} first question {:>7.1} ms, asked again {:>7.1}; first page {opened:>7.1}",
            r.class,
            asked.first().copied().unwrap_or_default(),
            asked.get(1).copied().unwrap_or_default(),
        );
        out.push(json!({"who": r.class, "question_ms": asked, "page_ms": opened}));
    }
    match &o.json {
        Some(p) => std::fs::write(p, format!("{:#}", json!({"first": out})))
            .map_err(|e| format!("{}: {e}", p.display())),
        None => Ok(()),
    }
}

fn run_all(o: &Opts, scratch: &Path) -> Result<(), String> {
    let root = root_of(o, scratch)?;
    let most = o.readers.iter().copied().max().unwrap_or(1);
    let (secrets, file) = tokens(&o.bin, (0..most).map(|i| identity(o, i).0), scratch)?;
    let (mut tiers, mut seen) = (Vec::new(), Vec::new());
    for &n in &o.readers {
        let (r, s) = tier(o, n, &root, &secrets, &file)?;
        print(&r);
        let _ = std::io::stdout().flush();
        tiers.push(r);
        seen.push(s);
    }
    let mut out = json!({"tiers": tiers});
    let mut wrong = 0;
    if o.check {
        let answers = check(o, most, &root, &secrets, &file, &seen)?;
        println!("answers: {answers}");
        wrong = answers["different"].as_object().map_or(0, serde_json::Map::len);
        out["answers"] = answers;
    }
    if let Some(p) = &o.json {
        std::fs::write(p, format!("{out:#}")).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    if wrong > 0 {
        return Err(format!(
            "{wrong} step(s) gave another answer than to a reader alone"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The page counts as shown only once each of its visuals has its data; the other pages' are
    /// asked for later, and the answer follows the data.
    #[test]
    fn a_page_is_shown_once_its_visuals_have_their_data() {
        let snap = |data: Value, other: Value| {
            json!({"report": {"active_page": "b", "pages": [
                {"name": "a", "visuals": [{"name": "x", "type": "card", "fields": ["f"], "data": other}]},
                {"name": "b", "visuals": [
                    {"name": "s", "type": "slicer", "data": {"rows": [["East"], ["West"]]}},
                    {"name": "t", "type": "tableEx", "data": data}]}]}})
        };
        assert!(shown(&snap(Value::Null, json!({}))).is_none());
        let one = shown(&snap(json!({"rows": [[1]]}), Value::Null)).unwrap();
        assert_eq!((one.page.as_str(), one.table.as_deref()), ("b", Some("t")));
        assert_eq!(
            one.slicers,
            [("s".to_owned(), vec![json!("East"), json!("West")])]
        );
        let same = shown(&snap(json!({"rows": [[1]]}), json!({}))).unwrap();
        let other = shown(&snap(json!({"rows": [[2]]}), Value::Null)).unwrap();
        assert!(one.answer == same.answer && one.answer != other.answer);
        assert!(one.rest && !same.rest, "the other page is still to come, or not");
    }
}
