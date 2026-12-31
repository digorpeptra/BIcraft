//! `every_command_survives_empty_and_hostile_params` (ROADMAP M11.4, AGENTS.md §3): every engine
//! command is run with `{}`, `null`, an array, wrong types, huge strings, deep nesting, extreme
//! numbers (JSON has no NaN or infinity: the largest doubles and integers stand in for them, and
//! their names as strings) and out-of-range indices, one parameter at a time over a valid
//! baseline built from the command's form (`command_ui.rs`), on
//!
//! - (a) an empty session,
//! - (b) a session with a sample PBIP project (model, data, report, theme, roles, cultures),
//! - (b2) the same model and report saved as a PBIX (VertiPaq data, the DataModel part),
//! - (c) the same project in server mode for a read-only caller (the reader gate of
//!   `Session::reader_check`, then the run).
//!
//! Each run must return `Ok` or `Err`, and an error must be one a user can read ([`unclear`]). A panic fails the test even though `Session::execute`
//! catches it: a panic hook records every panic of the process (worker threads included), so this
//! file is its own test binary and holds this one test. After each command the session must still
//! answer the reading commands and draw its snapshot.
//!
//! Paths: hostile strings go only to parameters that are not paths; path parameters get
//! absolute paths under the test's temporary folder, empty or NUL-bearing strings and
//! non-strings, so nothing is written outside the temporary folder.

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_engine::{
    COMMANDS, Command, ExternalOpener, Kind, Need, Obj, ServerConfig, Session, SnowflakeTokenSource,
    TokenSource,
};
use serde_json::{Map, Value, json};
use tempdir::TempDir;

static PANICS: Mutex<Vec<String>> = Mutex::new(Vec::new());

thread_local! {
    /// What the current thread is running, for the panic report.
    static CURRENT: RefCell<String> = const { RefCell::new(String::new()) };
    /// Panics on this thread (those of worker threads are only in [`PANICS`]).
    static MINE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn install_hook() {
    std::panic::set_hook(Box::new(|info| {
        MINE.with(|m| m.set(m.get().saturating_add(1)));
        let what = CURRENT.with(|c| c.borrow().clone());
        let thread = std::thread::current().name().unwrap_or("worker").to_string();
        let msg = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let at = info.location().map(|l| l.to_string()).unwrap_or_default();
        let mut p = PANICS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        p.push(format!("[{thread}] {what}: panicked at {at}: {msg}"));
    }));
}

fn set_current(what: String) {
    CURRENT.with(|c| *c.borrow_mut() = what);
}

/// Panics of this thread so far.
fn panic_count() -> usize {
    MINE.with(std::cell::Cell::get)
}

const DEPTH: usize = 120; // serde_json parses at most 128 levels: the deepest input a client sends

fn deep_array() -> Value {
    let mut v = json!(1);
    for _ in 0..DEPTH {
        v = Value::Array(vec![v]);
    }
    v
}

fn deep_object() -> Value {
    let mut v = json!(1);
    for _ in 0..DEPTH {
        let mut m = Map::new();
        m.insert("a".into(), v);
        v = Value::Object(m);
    }
    v
}

/// Members of the hostile objects given to `json` parameters (specs, themes, rules, patches).
const KEYS: &[&str] = &[
    "page",
    "visual",
    "name",
    "field",
    "role",
    "type",
    "value",
    "show",
    "color",
    "text",
    "x",
    "width",
    "pages",
    "visuals",
    "key",
    "table",
    "column",
    "fields",
    "gradient",
    "rules",
    "min",
    "max",
    "font_size",
    "object",
    "index",
    "values",
];

fn huge() -> String {
    "x".repeat(70_000)
}

/// Hostile values that are not strings.
fn non_strings() -> Vec<Value> {
    vec![
        Value::Null,
        json!(true),
        json!(false),
        json!(0),
        json!(-1),
        json!(-0.0),
        json!(1.5),
        json!(1e308),
        json!(-1e308),
        json!(5e-324),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(4_294_967_297u64),
        json!([]),
        json!([null]),
        json!([1e308, -1, "x"]),
        json!({}),
        json!({"": null}),
        json!({"a": {"b": []}}),
        deep_array(),
        deep_object(),
    ]
}

/// Hostile strings for parameters that are not paths.
fn strings() -> Vec<Value> {
    [
        "",
        " ",
        "\u{0}",
        "NaN",
        "Infinity",
        "-inf",
        "-1",
        "99999999999999999999",
        "😀\u{202e}'\"[]{}\\",
        "Sales[Amount]",
        "[Total]",
        "Sum(Sales[Amount])",
        "'",
        "]",
        "[",
        "(",
        "#",
        "=",
        "*",
        "Sales[Amount]=A",
        "T[C",
        "EVALUATE",
        "let",
        "\n\n",
        "fr-FR",
        "zz-ZZ-x",
    ]
    .iter()
    .map(|s| json!(s))
    .chain([json!(huge()), json!(format!("[{}]", huge()))])
    .collect()
}

/// Hostile strings for path parameters: never a relative path.
fn path_strings(tmp: &Path) -> Vec<Value> {
    vec![
        json!(""),
        json!("\u{0}"),
        json!(huge()),
        json!(tmp.join("nul\u{0}byte").to_string_lossy()),
        json!(tmp.join("missing").join("deep").join("x.pbix").to_string_lossy()),
        json!(tmp.to_string_lossy()),
        json!(tmp.join("hostile-out.pbix").to_string_lossy()),
        json!(tmp.join("hostile-out.png").to_string_lossy()),
    ]
}

/// The names of the sample's objects, for valid baselines.
#[derive(Clone, Default)]
struct Names {
    page: String,
    visual: String,
    partition: String,
    relationship: String,
}

/// Path parameters that read an existing file: the session folder's copy of the sample.
const READ_PATHS: &[(&str, &str)] = &[
    ("file.open", "path"),
    ("project.test", "path"),
    ("file.textconv", "file"),
    ("rdl.outline", "path"),
    ("file.diff", "a"),
    ("file.diff", "b"),
    ("file.convert", "from"),
    ("objects.import", "source"),
];

fn valid(id: &str, kind: Kind, name: &str, n: &Names, tmp: &Path) -> Value {
    if READ_PATHS.contains(&(id, name)) {
        return json!(tmp.join("Sample.pbip").to_string_lossy());
    }
    if (id, name) == ("theme.import", "path") {
        return json!(tmp.join("theme.json").to_string_lossy());
    }
    if (id, name) == ("identity.import", "path") {
        return json!(tmp.join("identity.json").to_string_lossy());
    }
    if (id, name) == ("translations.import", "path") {
        return json!(tmp.join("translations.csv").to_string_lossy());
    }
    if name == "query" {
        return json!("EVALUATE ROW(\"a\", [Total])");
    }
    // the bulk DAX edits (G144): a base measure of the sample, a search that finds something
    match (id, name) {
        ("measure.from_template", "measures") => return json!(["Total"]),
        ("model.replace_dax", "find") => return json!("SUM"),
        // Insert › Icons (G147): an icon of the set, so the baseline inserts one
        ("icon.add", "icon") => return json!("house"),
        // value styles (G152): a rule on the sample's Amount column, so the baseline sets one
        ("column.set_value_styles" | "column.value_styles", "styles") => {
            return json!({"rules": [{"when": {"gt": 1}, "style": {"color": "#AA0000", "background": "#00AA00"}}]});
        }
        // File › New from a template: the smallest template, so the baseline creates one
        ("template.new", "id") => return json!("plant"),
        _ => {}
    }
    match kind {
        Kind::Name(o) => json!(match o {
            Obj::Table => "Sales",
            Obj::Column => "Amount",
            Obj::Measure => "Total",
            Obj::Hierarchy => "Products",
            Obj::Partition => n.partition.as_str(),
            Obj::Expression => "Region",
            Obj::Relationship => n.relationship.as_str(),
            Obj::Role => "Readers",
            Obj::Culture => "fr-FR",
            Obj::CalculationGroup => "Time Calc",
            Obj::CalculationItem => "Current",
            Obj::Page => n.page.as_str(),
            Obj::Visual => n.visual.as_str(),
            Obj::ReportMeasure => "Report Total",
            Obj::DataRole => "Category",
            Obj::VisualType => "clusteredColumnChart",
            Obj::Profile => "dev",
        }),
        Kind::Text => json!(format!("Hostile {name}")),
        Kind::Field => json!("Sales[Amount]"),
        Kind::Dax | Kind::Code => json!("1"),
        Kind::M => json!("1"),
        Kind::Path => json!(tmp.join(format!("valid-{name}")).to_string_lossy()),
        Kind::Paths => json!([]),
        Kind::PathOrText => json!("A,B\n1,2\n"),
        Kind::Bool => json!(true),
        Kind::Integer => json!(1),
        Kind::Number => json!(10),
        Kind::Enum(values) => json!(values.first().copied().unwrap_or("")),
        Kind::Color => json!("#112233"),
        Kind::List => json!([]),
        Kind::Json => json!({}),
    }
}

/// Every parameter set a command is run with.
fn variants(c: &Command, n: &Names, tmp: &Path) -> Vec<Value> {
    let mut base = Map::new();
    for p in c.form.iter().filter(|p| p.required) {
        base.insert(p.name.into(), valid(c.id, p.kind, p.name, n, tmp));
    }
    let base = Value::Object(base);
    let mut out = vec![
        Value::Null,
        json!({}),
        json!([]),
        json!([{}]),
        json!(42),
        json!("x"),
        json!(true),
        deep_array(),
        deep_object(),
        json!({"__unknown__": 1}),
        base.clone(),
    ];
    for p in c.form {
        let is_path = matches!(p.kind, Kind::Path | Kind::Paths);
        let mut values = non_strings();
        if is_path {
            values.extend(path_strings(tmp));
            values.push(json!([huge()]));
        } else {
            values.extend(strings());
        }
        match p.kind {
            // lists of hostile items, objects with hostile members
            Kind::List | Kind::Json => {
                if p.kind == Kind::List {
                    values.extend(non_strings().into_iter().chain(strings()).map(|v| json!([v])));
                }
                let few = [
                    Value::Null,
                    json!(-1),
                    json!(1e308),
                    json!(u64::MAX),
                    json!([]),
                    json!({}),
                    deep_object(),
                    json!(""),
                    json!("\u{0}"),
                    json!(huge()),
                    json!("Sales[Amount]"),
                    json!("NaN"),
                ];
                for key in KEYS {
                    if p.kind == Kind::List {
                        values.extend(few.iter().map(|v| json!([{*key: v}])));
                    } else {
                        values.extend(few.iter().map(|v| json!({*key: v})));
                    }
                }
            }
            _ => {}
        }
        values.push(valid(c.id, p.kind, p.name, n, tmp));
        for v in values {
            let mut params = base.clone();
            if let Some(m) = params.as_object_mut() {
                m.insert(p.name.into(), v);
            }
            out.push(params);
        }
    }
    out
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p)
        .unwrap_or_else(|e| panic!("sample setup: {id}: {e}"))
}

/// Writes the sample project `Sample.pbip` into `dir`.
fn build_sample(dir: &Path) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Sample"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Sales", "csv": "Product,Region,Amount,Date\nA,North,1.5,2025-01-01\nB,South,2,2025-01-02\nA,South,-3,2025-01-03\n,North,0,2025-01-04\n"}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Product", "csv": "Product,Name\nA,Alpha\nB,Beta\n"}),
    );
    for (id, p) in [
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Double", "data_type": "double", "expression": "Sales[Amount] * 2"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Product]", "to": "Product[Product]"}),
        ),
        (
            "hierarchy.add",
            json!({"table": "Product", "name": "Products", "levels": ["Product", "Name"]}),
        ),
        ("role.add", json!({"name": "Readers"})),
        (
            "role.set_filter",
            json!({"role": "Readers", "table": "Sales", "filter_expression": "Sales[Amount] > 0"}),
        ),
        ("culture.add", json!({"name": "fr-FR"})),
        (
            "translation.set",
            json!({"culture": "fr-FR", "object": {"table": "Sales"}, "property": "caption", "value": "Ventes"}),
        ),
        (
            "expression.add",
            json!({"name": "Region", "expression": "\"North\" meta [IsParameterQuery = true, Type = \"Text\", IsParameterQueryRequired = true]"}),
        ),
        ("calculation_group.add", json!({"name": "Time Calc"})),
        (
            "calculation_item.add",
            json!({"group": "Time Calc", "name": "Current", "expression": "SELECTEDMEASURE()"}),
        ),
        ("report.new", json!({})),
    ] {
        run(&mut s, id, p);
    }
    // a small page: its size is what drawing it costs, for every variant of the commands that do
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "page.add",
        json!({"display_name": "First", "width": 240, "height": 180}),
    );
    run(&mut s, "page.remove", json!({"page": first}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (ty, x, fields) in [
        (
            "clusteredColumnChart",
            0,
            json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
        ),
        (
            "slicer",
            120,
            json!([{"role": "Values", "field": "Sales[Product]"}]),
        ),
        (
            "tableEx",
            0,
            json!([{"role": "Values", "field": "Product[Name]"}, {"role": "Values", "field": "[Total]"}]),
        ),
        ("card", 120, json!([{"role": "Values", "field": "[Total]"}])),
    ] {
        let y = if ty == "tableEx" || ty == "card" { 90 } else { 0 };
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": x, "y": y, "width": 120, "height": 90, "fields": fields}),
        );
    }
    run(
        &mut s,
        "page.add",
        json!({"display_name": "Second", "width": 240, "height": 180}),
    );
    run(
        &mut s,
        "report_measure.add",
        json!({"table": "Sales", "name": "Report Total", "expression": "[Total] + 1"}),
    );
    run(
        &mut s,
        "theme.set_colors",
        json!({"data_colors": ["#112233", "#445566"]}),
    );
    run(&mut s, "project.new", json!({"dir": dir, "name": "Sample"}));
    run(&mut s, "theme.export", json!({"path": dir.join("theme.json")}));
    run(
        &mut s,
        "identity.export",
        json!({"name": "Press", "path": dir.join("identity.json")}),
    );
    // the translation spreadsheet translations.import reads (G150)
    run(
        &mut s,
        "translations.export",
        json!({"out": dir.join("translations.csv")}),
    );
    // the same model and report as a PBIX, with its VertiPaq data
    run(&mut s, "file.save_as", json!({"path": dir.join("Sample.pbix")}));
    std::fs::write(
        dir.join("bicraft.env.yaml"),
        "profiles:\n  dev:\n    parameters:\n      Region: South\n",
    )
    .unwrap();
}

fn names(s: &Session) -> Names {
    let mut n = Names::default();
    if let Some(r) = &s.report
        && let Some(p) = r.pages.first()
    {
        n.page = p.name.clone();
        // the chart: saved visuals come back in the order of their drawn names
        let chart = |v: &&bicraft_report::Visual| v.visual_type.as_deref() == Some("clusteredColumnChart");
        n.visual = p
            .visuals
            .iter()
            .find(chart)
            .map(|v| v.name.clone())
            .unwrap_or_default();
    }
    if let Some(m) = &s.model {
        n.partition = m
            .tables
            .iter()
            .find(|t| t.name == "Sales")
            .and_then(|t| t.partitions.first())
            .map(|p| p.name.clone())
            .unwrap_or_default();
        n.relationship = m
            .relationships
            .first()
            .map(|r| r.name.clone())
            .unwrap_or_default();
    }
    n
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind3 {
    Empty,
    Sample,
    Pbix,
    Reader,
}

/// Whether the command may read or write files of its session's folder: it takes a path, or works
/// on the open file. The others open the sample where it is: copying and deleting its folder took
/// longer than most of them. `every_command_…` checks that the sample is left as it was.
fn uses_files(c: &Command) -> bool {
    let takes_path = |k: Kind| matches!(k, Kind::Path | Kind::Paths | Kind::PathOrText);
    let works_on_file = |n: &Need| {
        !matches!(
            n,
            Need::Model | Need::Report | Need::NoReport | Need::Undo | Need::Redo
        )
    };
    c.form.iter().any(|p| takes_path(p.kind))
        || !c.server.paths.is_empty()
        || c.enabled.iter().any(works_on_file)
        || ["file.", "project.", "recovery.", "view.kept", "macro."]
            .iter()
            .any(|p| c.id.starts_with(p))
}

/// Every file under `dir` with its bytes.
fn contents(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(contents(&p));
        } else {
            out.insert(p.clone(), std::fs::read(&p).unwrap());
        }
    }
    out
}

/// A fresh session of kind `k` with the sample of folder `tmp` open.
fn session(k: Kind3, tmp: &Path) -> Session {
    let mut s = match k {
        Kind3::Empty => return Session::new(),
        Kind3::Sample | Kind3::Pbix => Session::new(),
        Kind3::Reader => Session::server(ServerConfig::new(tmp).unwrap()),
    };
    let path = match k {
        Kind3::Reader => "Sample.pbip".to_string(),
        Kind3::Pbix => tmp.join("Sample.pbix").to_string_lossy().into_owned(),
        _ => tmp.join("Sample.pbip").to_string_lossy().into_owned(),
    };
    s.execute("file.open", &json!({"path": path}))
        .unwrap_or_else(|e| panic!("open the sample: {e}"));
    if k != Kind3::Reader {
        // a step to undo and one to redo
        for (id, p) in [
            ("table.add", json!({"name": "Scratch 1"})),
            ("table.add", json!({"name": "Scratch 2"})),
            ("edit.undo", json!({})),
        ] {
            run(&mut s, id, p);
        }
    }
    s
}

/// Nothing is launched, what is printed goes to `dir`, and no token is ever found.
fn harmless(s: &mut Session, dir: &Path) {
    s.print_dir = Some(dir.join("printed"));
    s.external_opener = Some(ExternalOpener(Arc::new(|_| Ok(()))));
    // `view.kept {forget: true}` and `model.forget_data {cache: true}` empty this folder, never the user's
    s.set_kept_folder(dir.join("kept"));
    s.set_last_state();
    // sign-ins are remembered in memory, never in the user's credential store
    s.sign_ins = bicraft_engine::signin::SignIns::with_store(Arc::new(
        bicraft_auth::signin_store::MemoryStore::default(),
    ));
    s.token_source = Some(TokenSource(Arc::new(|| Err("no token in this test".into()))));
    s.snowflake_token_source = Some(SnowflakeTokenSource(Arc::new(|| {
        Err("no token in this test".into())
    })));
}

/// The session still answers: the reading commands run without a panic, those that must succeed
/// succeed, and the snapshot draws.
fn check_valid(s: &mut Session, k: Kind3, problems: &mut Vec<String>, id: &str) {
    for (cmd, must) in [
        ("session.revision", true),
        ("file.inspect", s.source.is_some()),
        ("edit.history", true),
        ("view.interactions", true),
        ("model.summary", false),
        ("model.validate", false),
        ("report.summary", false),
        ("report.validate", false),
    ] {
        let r = s.execute(cmd, &json!({}));
        if let Err(e) = &r
            && (e.starts_with("internal error") || (must && k != Kind3::Reader))
        {
            problems.push(format!("{k:?} after `{id}`: {cmd} fails: {e}"));
        }
        if s.model.is_some()
            && cmd == "model.validate"
            && let Err(e) = r
        {
            problems.push(format!(
                "{k:?} after `{id}`: model.validate fails on a model: {e}"
            ));
        }
    }
    let _ = s.snapshot();
}

/// What one command did in one kind of session.
struct Swept {
    kind: Kind3,
    id: &'static str,
    problems: Vec<String>,
    /// The refusals [`unclear`] finds fault with.
    unclear: BTreeSet<String>,
    runs: usize,
    oks: usize,
    took: Duration,
}

/// A refusal without the long texts it repeats.
fn cut(e: &str) -> String {
    e.split(' ')
        .map(|w| if w.len() > 200 { "…" } else { w })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Why somebody who does not know the program could not read refusal `e`, for what a program can
/// tell. (The hostile strings themselves hold none of these.)
fn unclear(e: &str) -> Option<&'static str> {
    let marks = [
        (
            "(os error ",
            "gives the system's error number in place of what to do",
        ),
        ("EOCD", "uses the ZIP format's own words"),
        ("Some(", "shows a value as the program writes it"),
        ("Error {", "shows a value as the program writes it"),
        (".rs:", "names a file of the program's source"),
        ("    ", "has a run of spaces"),
        ("; ;", "has an empty part"),
    ];
    if e.starts_with("internal") && !e.contains("about.diagnostics") {
        return Some("is a fault of the program that does not say what to do");
    }
    if e.starts_with([':', ';', ',']) || e.trim_end().ends_with([':', ';', ',']) || !e.contains(' ') {
        return Some("has nothing before or after its punctuation, or is one word");
    }
    marks.iter().find(|(m, _)| e.contains(m)).map(|(_, why)| *why)
}

/// The command that puts a new document in the session, whatever the session held: once a run has
/// succeeded, the session of every kind holds the same one. The empty session goes through every
/// parameter set, the others stop at that first success (each run is a whole template).
const NEW_DOCUMENT: &str = "template.new";

/// Every parameter set of a command, in a session of its own, and a folder of its own (`dir`, a
/// copy of the sample, empty for an empty session) when it may touch files.
fn sweep(k: Kind3, c: &Command, template: &Path, dir: &Path) -> Swept {
    let mut problems = Vec::new();
    let mut unclear_refusals = BTreeSet::new();
    let (mut runs, mut oks) = (0usize, 0usize);
    let t0 = Instant::now();
    let own_dir = uses_files(c);
    let dir = if own_dir { dir } else { template };
    if own_dir {
        std::fs::create_dir_all(dir).unwrap();
        if k != Kind3::Empty {
            copy_dir(template, dir);
        }
    }
    let mut s = session(k, dir);
    let n = names(&s);
    for (j, p) in variants(c, &n, dir).into_iter().enumerate() {
        harmless(&mut s, dir);
        set_current(format!("{k:?} `{}` variant {j}", c.id));
        // written for a failure only: some variants are long, and there are half a million
        let short = || p.to_string().chars().take(160).collect::<String>();
        let before = panic_count();
        if k == Kind3::Reader && s.reader_check(c.id, &p).is_err() {
            continue;
        }
        runs += 1;
        let r = s.execute(c.id, &p);
        oks += usize::from(r.is_ok());
        if let Err(e) = &r
            && let Some(why) = unclear(e)
        {
            unclear_refusals.insert(format!("`{}` {why}: {}", c.id, cut(e)));
        }
        if let Err(e) = &r
            && e.starts_with("internal error")
        {
            problems.push(format!("{k:?} `{}` variant {j} {}: {e}", c.id, short()));
        }
        if panic_count() != before {
            problems.push(format!("{k:?} `{}` variant {j} {}: panicked", c.id, short()));
        }
        if c.id == NEW_DOCUMENT && k != Kind3::Empty && r.is_ok() {
            break;
        }
    }
    // (a reader is refused every run of most commands: nothing touched the session)
    if runs > 0 {
        harmless(&mut s, dir);
        set_current(format!("{k:?} validity after `{}`", c.id));
        let before = panic_count();
        check_valid(&mut s, k, &mut problems, c.id);
        if panic_count() != before {
            problems.push(format!("{k:?} after `{}`: the validity checks panicked", c.id));
        }
    }
    drop(s);
    if own_dir {
        let _ = std::fs::remove_dir_all(dir);
    }
    Swept {
        kind: k,
        id: c.id,
        problems,
        unclear: unclear_refusals,
        runs,
        oks,
        took: t0.elapsed(),
    }
}

/// The commands in the four kinds of session, shared by one thread per core: a kind whose
/// commands take long does not wait on one thread while the others are done. Each command has a
/// session of its own, so the order changes nothing.
fn sweep_all(template: &Path, root: &Path) -> Vec<Swept> {
    // (the readers last: most of their commands are refused, so no long one ends the test alone)
    let kinds = [Kind3::Empty, Kind3::Pbix, Kind3::Sample, Kind3::Reader];
    let tasks: Vec<(Kind3, usize)> = kinds
        .into_iter()
        .flat_map(|k| (0..COMMANDS.len()).map(move |i| (k, i)))
        .collect();
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(4, usize::from).max(4);
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|n| {
                let (tasks, next) = (&tasks, &next);
                std::thread::Builder::new()
                    .name(format!("sweep {n}"))
                    .spawn_scoped(scope, move || {
                        let mut done = Vec::new();
                        while let Some(&(k, i)) = tasks.get(next.fetch_add(1, Ordering::Relaxed)) {
                            done.push(sweep(k, &COMMANDS[i], template, &root.join(format!("{k:?}-{i}"))));
                        }
                        done
                    })
                    .unwrap()
            })
            .collect();
        let lost = || -> Vec<Swept> {
            // the hook only records: say what stopped the thread (the lock let go, the hook takes it)
            let recorded = PANICS.lock().map(|p| p.clone()).unwrap_or_default();
            recorded.iter().for_each(|p| eprintln!("{p}"));
            panic!("a thread of the sweep stopped");
        };
        let join = |w: std::thread::ScopedJoinHandle<'_, Vec<Swept>>| w.join().unwrap_or_else(|_| lost());
        workers.into_iter().flat_map(join).collect()
    })
}

#[test]
fn every_command_survives_empty_and_hostile_params() {
    install_hook();
    // nothing may be written outside the temporary folder: the working directory is watched
    let cwd = std::env::current_dir().unwrap();
    let listing = |dir: &Path| -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    };
    let cwd_before = listing(&cwd);
    let tmp = TempDir::new("engine-hostile-params");
    let template = tmp.path().join("template");
    std::fs::create_dir_all(&template).unwrap();
    build_sample(&template);
    let sample = contents(&template);
    let mut results = sweep_all(&template, tmp.path());
    // the checks below say what they found
    let _ = std::panic::take_hook();
    assert_eq!(
        results.len(),
        4 * COMMANDS.len(),
        "every command ran in every kind of session"
    );
    assert!(
        contents(&template) == sample,
        "a command that `uses_files` does not name changed the shared sample"
    );
    let cwd_after = listing(&cwd);
    let written: Vec<&String> = cwd_after.iter().filter(|f| !cwd_before.contains(f)).collect();
    assert!(
        written.is_empty(),
        "files written into the working directory {}: {written:?}",
        cwd.display()
    );
    let panics = PANICS.lock().unwrap().clone();
    let mut report = String::new();
    for k in [Kind3::Empty, Kind3::Sample, Kind3::Pbix, Kind3::Reader] {
        let of: Vec<&Swept> = results.iter().filter(|r| r.kind == k).collect();
        let runs: usize = of.iter().map(|r| r.runs).sum();
        let never_ok: Vec<&str> = of.iter().filter(|r| r.oks == 0).map(|r| r.id).collect();
        eprintln!(
            "{k:?}: {runs} runs, {} problems; no run succeeded for {} commands: {never_ok:?}",
            of.iter().map(|r| r.problems.len()).sum::<usize>(),
            never_ok.len()
        );
    }
    results.sort_by_key(|r| std::cmp::Reverse(r.took));
    for r in results.iter().take(12) {
        eprintln!(
            "{:?} `{}`: {} runs, {} ok, {:.1?}",
            r.kind, r.id, r.runs, r.oks, r.took
        );
    }
    for p in results.iter().flat_map(|r| &r.problems).take(200) {
        report.push_str(&format!("{p}\n"));
    }
    for p in panics.iter().take(200) {
        report.push_str(&format!("{p}\n"));
    }
    let unclear: BTreeSet<&String> = results.iter().flat_map(|r| &r.unclear).collect();
    assert!(
        unclear.is_empty(),
        "{} refusals a user could not read:\n{}",
        unclear.len(),
        unclear
            .iter()
            .take(100)
            .map(|e| format!("{e}\n"))
            .collect::<String>()
    );
    assert!(
        panics.is_empty() && results.iter().all(|r| r.problems.is_empty()),
        "{} panics:\n{report}",
        panics.len()
    );
}
