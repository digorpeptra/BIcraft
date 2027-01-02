//! Step tables kept between evaluations (`eval/reuse.rs`, G221): a step below a group by starts
//! from the kept table, a file changed on disk is read again, a cancelled evaluation stops and
//! keeps nothing, hostile steps still fail, and the privacy firewall sees what a kept table holds.
//! The keys by structure (`eval/step_keys.rs`): a step renamed or moved keeps the tables, and a
//! table read from the store equals the evaluated one on generated queries, whatever the names.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::*;
use crate::connect::{Arg, ConnectError, ConnectErrorKind, Connector, Connectors, Source};
use crate::privacy::{Level, Privacy, SourceLevel, normalize};

/// A folder holding `sales.csv`: `rows` rows of a region and a quantity.
fn folder(rows: usize) -> crate::tempdir::TempDir {
    let tmp = crate::tempdir::TempDir::new("reuse");
    write_sales(&tmp, rows, 1);
    tmp
}

fn write_sales(dir: &std::path::Path, rows: usize, qty: usize) {
    let mut text = String::from("Region,Qty\n");
    for i in 0..rows {
        text.push_str(&format!("R{},{}\n", i % 5, qty + i % 3));
    }
    std::fs::write(dir.join("sales.csv"), text).unwrap();
}

/// The query over `sales.csv` with its last step `last`, wrapped as `query.preview` wraps it.
fn preview(dir: &std::path::Path, last: &str) -> String {
    let file = dir.join("sales.csv");
    format!(
        "let\n    __p =\nlet\n    Source = Csv.Document(File.Contents(\"{}\"), [Delimiter = \",\", Encoding = 65001]),\n    \
         Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars = true]),\n    \
         Typed = Table.TransformColumnTypes(Promoted, {{{{\"Region\", type text}}, {{\"Qty\", Int64.Type}}}}),\n    \
         Grouped = Table.Group(Typed, {{\"Region\"}}, {{{{\"Qty\", each List.Sum([Qty]), type number}}}}),\n    \
         Sorted = Table.Sort(Grouped, {{{{\"Region\", Order.Ascending}}}}),\n    \
         Last = {last}\nin\n    Last\nin\n    Table.FirstN(__p, 1001)",
        file.to_string_lossy().replace('"', "\"\"")
    )
}

fn options(dir: &std::path::Path, store: &Arc<StepStore>) -> (SourceOptions, StepReuse) {
    let reuse = StepReuse::new(Arc::clone(store));
    let opts = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        reuse: Some(reuse.clone()),
        ..SourceOptions::default()
    };
    (opts, reuse)
}

const DOUBLED: &str = "Table.AddColumn(Sorted, \"Double\", each [Qty] * 2, type number)";
const TRIPLED: &str = "Table.AddColumn(Sorted, \"Triple\", each [Qty] * 3, type number)";

#[test]
fn an_edit_below_a_group_by_starts_from_the_step_above_it() {
    let dir = folder(2_000);
    let store = Arc::new(StepStore::new(64 << 20));
    let (opts, first) = options(&dir, &store);
    load_m_with(&preview(&dir, DOUBLED), &opts).unwrap();
    assert!(first.report().kept.is_empty(), "{:?}", first.report());
    assert!(first.report().evaluated.iter().any(|s| s == "Grouped"));
    assert!(!store.is_empty());

    // the last step edited: the steps above it are read from what the first evaluation kept
    let (opts, second) = options(&dir, &store);
    let edited = load_m_with(&preview(&dir, TRIPLED), &opts).unwrap();
    let report = second.report();
    assert_eq!(report.kept, vec!["Sorted".to_string()], "{report:?}");
    assert_eq!(report.evaluated, vec!["Last".to_string()], "{report:?}");
    // the same rows as an evaluation that keeps nothing
    let plain = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    assert_eq!(edited, load_m_with(&preview(&dir, TRIPLED), &plain).unwrap());
}

/// A step whose cells are errors about a record, an operator or a conversion is kept with their details.
#[test]
fn a_step_of_errors_is_kept_with_their_details() {
    let dir = folder(200);
    let store = Arc::new(StepStore::new(64 << 20));
    let wrong = "Table.AddColumn(Grouped, \"X\", each if [Region] = \"R1\" then [Nope] else if [Region] = \"R2\" then [Region] + 1 else [Region] as number)";
    let query = |last: &str| {
        preview(&dir, last).replace("Table.Sort(Grouped, {{\"Region\", Order.Ascending}})", wrong)
    };
    let details = |n: usize| {
        query(&format!(
            "Table.FromRecords(List.Transform({{0..4}}, each let r = Sorted{{_}}, e = (try r[X])[Error] in [N = Text.Combine(Record.FieldNames(e[Detail]), \",\"), K = {n}]))"
        ))
    };
    let (opts, _) = options(&dir, &store);
    load_m_with(&details(1), &opts).unwrap();
    let (opts, again) = options(&dir, &store);
    let kept = load_m_with(&details(2), &opts).unwrap();
    let report = again.report();
    assert_eq!(report.kept, vec!["Sorted".to_string()], "{report:?}");
    let plain = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    assert_eq!(kept, load_m_with(&details(2), &plain).unwrap());
    let names: Vec<String> = kept.columns()[0]
        .values
        .iter()
        .map(|v| format!("{v:?}"))
        .collect();
    let all = names.join(" ");
    for want in ["Region,Qty", "Operator,Left,Right", "Value,Type"] {
        assert!(all.contains(want), "{want}: {all}");
    }
}

/// The index a lookup makes of a kept table's column counts in the room of the kept tables (G1044).
#[test]
fn an_index_made_in_a_kept_table_counts_in_its_room() {
    let dir = folder(2_000);
    let store = Arc::new(StepStore::new(64 << 20));
    let show = |last: &str| {
        let (opts, reuse) = options(&dir, &store);
        load_m_with(&preview(&dir, last), &opts).unwrap();
        reuse.report()
    };
    show(DOUBLED);
    let before = store.recount();
    let looked = "Table.AddColumn(Table.FirstN(Typed, 50), \"All\", each Sorted{[Region = [Region]]}[Qty])";
    let report = show(looked);
    assert!(report.kept.contains(&"Sorted".to_string()), "{report:?}");
    assert!(store.recount() > before, "{before} bytes: no index was made");
    assert_eq!(store.bytes(), store.recount());
}

#[test]
fn a_source_file_changed_on_disk_is_read_again() {
    let dir = folder(500);
    let store = Arc::new(StepStore::new(64 << 20));
    let (opts, _) = options(&dir, &store);
    let before = load_m_with(&preview(&dir, DOUBLED), &opts).unwrap();
    write_sales(&dir, 600, 7);
    let (opts, again) = options(&dir, &store);
    let after = load_m_with(&preview(&dir, DOUBLED), &opts).unwrap();
    let report = again.report();
    assert!(report.kept.is_empty(), "{report:?}");
    assert!(report.evaluated.iter().any(|s| s == "Source"), "{report:?}");
    assert_ne!(before, after);
    let plain = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    assert_eq!(after, load_m_with(&preview(&dir, DOUBLED), &plain).unwrap());
}

/// G244: the rows a group by reads are kept though they take more than one table's share, so an edit
/// of the group by, or of a step just above it, does not read the file again; within the budget, and
/// without dropping the small tables below.
#[test]
fn an_edit_of_a_group_by_starts_from_the_large_table_above_it() {
    let dir = folder(20_000);
    let query = |last: &str, sum: &str| {
        let steps = "Net = Table.AddColumn(Typed, \"Net\", each [Qty] * 2, type number), \
                     Named = Table.RenameColumns(Net, {{\"Net\", \"Value\"}}), \
                     Known = Table.SelectRows(Named, each [Qty] > 1), Grouped =";
        preview(&dir, last)
            .replace("Grouped =", steps)
            .replace("Table.Group(Typed", "Table.Group(Known")
            .replace("List.Sum([Qty])", sum)
    };
    // the rows of `Known` take 320 kB, over a quarter of the budget; with the columns `Named`, `Net`
    // and `Typed` share, 800 kB, under three quarters of it
    let budget = 1_200_000;
    let store = Arc::new(StepStore::new(budget));
    let show = |m: &str| {
        let (opts, reuse) = options(&dir, &store);
        let got = load_m_with(m, &opts).unwrap();
        let plain = SourceOptions {
            file_roots: vec![dir.to_path_buf()],
            ..SourceOptions::default()
        };
        assert_eq!(got, load_m_with(m, &plain).unwrap(), "{m}");
        assert!(store.bytes() <= budget, "{} bytes kept", store.bytes());
        assert_eq!(store.bytes(), store.recount());
        reuse.report()
    };
    let first = show(&query(DOUBLED, "List.Sum([Qty])"));
    assert!(first.kept.is_empty(), "{first:?}");
    let sum = show(&query(DOUBLED, "List.Max([Value])"));
    assert_eq!(sum.kept, ["Known"], "{sum:?}");
    assert_eq!(sum.evaluated, ["Last", "Sorted", "Grouped"], "{sum:?}");
    let above = show(&query(DOUBLED, "List.Max([Value])").replace("[Qty] > 1", "[Qty] > 2"));
    assert_eq!(above.kept, ["Named"], "{above:?}");
    // the small tables are still there
    let below = show(&query(TRIPLED, "List.Sum([Qty])"));
    assert_eq!(below.kept, ["Sorted"], "{below:?}");
    // a budget whose three quarters hold `Known` but not `Named` too
    let store = Arc::new(StepStore::new(1_000_000));
    let shown = |m: &str| {
        let (opts, reuse) = options(&dir, &store);
        load_m_with(m, &opts).unwrap();
        reuse.report()
    };
    shown(&query(DOUBLED, "List.Sum([Qty])"));
    let sum = shown(&query(DOUBLED, "List.Max([Value])"));
    assert_eq!(sum.kept, ["Known"], "{sum:?}");
    let above = shown(&query(DOUBLED, "List.Max([Value])").replace("[Qty] > 1", "[Qty] > 2"));
    assert!(above.kept.is_empty(), "{above:?}");
    // nothing small below the large tables: they are not kept
    let store = Arc::new(StepStore::new(budget));
    let (opts, _) = options(&dir, &store);
    let long = "let __p = let Source = Table.FromColumns({List.Numbers(1, 90000)}, {\"a\"}), \
                Last = Table.AddColumn(Source, \"b\", each [a] + 1) in Last in Table.RowCount(__p)";
    let long = format!("let N = {long} in #table({{\"n\"}}, {{{{N}}}})");
    load_m_with(&long, &opts).unwrap();
    assert_eq!(store.len(), 0);
}

/// Whatever is kept, read and dropped, the bytes counted are those of the tables held, a column that
/// several of them share counted once, and never more than the budget.
#[test]
fn the_bytes_kept_are_counted_once_and_bounded() {
    let mut r = Rng(0x0f0f_1234_5678_9abc);
    let budget = 60_000;
    let store = Arc::new(StepStore::new(budget));
    let (mut most, mut dropped) = (0, 0);
    for _ in 0..150 {
        let rows = 50 + r.below(500);
        let steps = owned(&[
            ("Source", "#table({\"a\"}, List.Transform({1..ROWS}, each {_}))"),
            (
                "Text",
                "Table.AddColumn(Source, \"t\", each \"t\" & Text.From(Number.Mod(_[a], K)))",
            ),
            ("Same", "Table.RenameColumns(Text, {{\"t\", \"u\"}})"),
            ("Some", "Table.SelectRows(Same, each [a] > K)"),
            (
                "Small",
                "Table.Group(Some, {\"u\"}, {{\"n\", each Table.RowCount(_)}})",
            ),
        ]);
        let k = 1 + r.below(9);
        let steps: Vec<(String, String)> = steps
            .into_iter()
            .map(|(n, e)| {
                (
                    n,
                    e.replace("ROWS", &rows.to_string()).replace('K', &k.to_string()),
                )
            })
            .collect();
        let m = wrapped(&steps, "Small");
        assert_eq!(reused(&m, &[], &store).0, evaluated(&m, &[]));
        assert!(store.bytes() <= budget, "{}", store.bytes());
        assert_eq!(store.bytes(), store.recount());
        dropped += usize::from(store.len() < most);
        most = most.max(store.len());
    }
    assert!(dropped > 10, "{dropped}");
    store.clear();
    assert_eq!((store.bytes(), store.recount()), (0, 0));
}

fn cancelled(r: Result<TableData, Error>) -> bool {
    matches!(r, Err(Error::LimitExceeded(m)) if m == CANCELLED)
}

#[test]
fn a_cancelled_evaluation_stops_and_keeps_nothing() {
    let dir = folder(2_000);
    let store = Arc::new(StepStore::new(64 << 20));
    // raised before it starts: it stops at its first budget check
    let flag = Arc::new(AtomicBool::new(true));
    let (mut opts, _) = options(&dir, &store);
    opts.cancel = Some(Cancel::new(vec![Arc::clone(&flag)]));
    assert!(cancelled(load_m_with(&preview(&dir, DOUBLED), &opts)));
    assert!(store.is_empty(), "nothing kept");

    // raised while it runs: a long evaluation stops instead of answering
    let long = "let\n    __p =\nlet\n    Numbers = List.Numbers(1, 5000000),\n    \
                Total = List.Accumulate(Numbers, 0, (s, x) => s + x),\n    \
                Out = #table({\"Total\"}, {{Total}})\nin\n    Out\nin\n    Table.FirstN(__p, 1001)";
    let flag = Arc::new(AtomicBool::new(false));
    let (mut opts, _) = options(&dir, &store);
    opts.cancel = Some(Cancel::new(vec![Arc::clone(&flag)]));
    let raise = {
        let flag = Arc::clone(&flag);
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            flag.store(true, Ordering::Relaxed);
        })
    };
    let r = load_m_with(long, &opts);
    raise.join().unwrap();
    assert!(cancelled(r), "the evaluation ran to its end");
    assert!(store.is_empty(), "nothing kept");

    // the next evaluation, not cancelled, answers
    let (opts, _) = options(&dir, &store);
    assert!(load_m_with(&preview(&dir, DOUBLED), &opts).is_ok());
}

#[test]
fn hostile_steps_still_fail_with_reuse() {
    let dir = folder(10);
    let store = Arc::new(StepStore::new(1 << 20));
    let huge = "x".repeat(2 << 20);
    let plain = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    for (q, fails) in [
        (
            "let\n    __p =\nlet\n    A = A + 1\nin\n    A\nin\n    Table.FirstN(__p, 10)".to_string(),
            true,
        ),
        (
            "let\n    __p =\nlet\n    A = @A\nin\n    #table({\"a\"}, {{1}})\nin\n    Table.FirstN(__p, 10)".to_string(),
            false,
        ),
        (
            "let\n    __p =\nlet\n    A = B, B = A, T = #table({\"a\"}, {{A}})\nin\n    T\nin\n    Table.FirstN(__p, 10)".to_string(),
            false,
        ),
        (
            "let\n    __p =\nlet\n    A = __p\nin\n    A\nin\n    Table.FirstN(__p, 10)".to_string(),
            true,
        ),
        (
            format!(
                "let\n    __p =\nlet\n    A = \"{huge}\",\n    T = #table({{\"a\"}}, {{{{A}}}})\nin\n    T\nin\n    Table.FirstN(__p, 10)"
            ),
            true,
        ),
    ] {
        let alone = format!("{:?}", load_m_with(&q, &plain));
        assert_eq!(alone.starts_with("Err"), fails, "{}", alone.get(..200).unwrap_or(&alone));
        // twice: the second one may read what the first kept
        for _ in 0..2 {
            let (opts, _) = options(&dir, &store);
            assert_eq!(format!("{:?}", load_m_with(&q, &opts)), alone);
        }
    }
}

/// `Web.Contents(url)`: answers `ok` and logs the URL.
struct FakeWeb(Arc<Mutex<Vec<String>>>);

impl Connector for FakeWeb {
    fn name(&self) -> &'static str {
        "web"
    }
    fn handles(&self, function: &str) -> bool {
        function == "Web.Contents"
    }
    fn open(&self, _: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Err(ConnectError::new(ConnectErrorKind::Unsupported, "binary only"))
    }
    fn returns_binary(&self, _: &str) -> bool {
        true
    }
    fn contents(&self, _: &str, args: &[Arg], _: usize) -> Result<Vec<u8>, ConnectError> {
        if let Some(Arg::Text(u)) = args.first() {
            self.0.lock().unwrap().push(u.clone());
        }
        Ok(b"ok".to_vec())
    }
}

#[test]
fn a_kept_table_carries_its_private_data_through_the_firewall() {
    let tmp = crate::tempdir::TempDir::new("reuse-firewall");
    std::fs::write(tmp.join("secret.txt"), "SECRET42").unwrap();
    let folder = tmp.to_string_lossy().to_string();
    let web = "https://w.example/api";
    let sent = Arc::new(Mutex::new(Vec::new()));
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(FakeWeb(Arc::clone(&sent))));
    let store = Arc::new(StepStore::new(1 << 20));
    let opts = |reuse: &StepReuse| SourceOptions {
        file_roots: vec![tmp.to_path_buf()],
        connectors: connectors.clone(),
        privacy: Privacy {
            enforce: true,
            levels: vec![
                SourceLevel {
                    kind: "file".into(),
                    source: normalize("file", &folder),
                    level: Level::Private,
                },
                SourceLevel {
                    kind: "web".into(),
                    source: normalize("web", web),
                    level: Level::Public,
                },
            ],
            query: "Q".into(),
        },
        reuse: Some(reuse.clone()),
        ..SourceOptions::default()
    };
    let secret = format!(
        "K = #table({{\"s\"}}, {{{{Text.FromBinary(File.Contents(\"{}\"))}}}})",
        tmp.join("secret.txt").to_string_lossy()
    );
    // the step reading the private file is kept
    let first = StepReuse::new(Arc::clone(&store));
    let counted = format!(
        "let\n    __p =\nlet\n    {secret},\n    N = #table({{\"n\"}}, {{{{Table.RowCount(K)}}}})\nin\n    N\nin\n    Table.FirstN(__p, 10)"
    );
    load_m_with(&counted, &opts(&first)).unwrap();
    // read from what was kept, its value still may not reach a public web source
    let second = StepReuse::new(Arc::clone(&store));
    let leaked = format!(
        "let\n    __p =\nlet\n    {secret},\n    R = Web.Contents(\"{web}?q=\" & K{{0}}[s]),\n    \
         N = #table({{\"n\"}}, {{{{Binary.Length(R)}}}})\nin\n    N\nin\n    Table.FirstN(__p, 10)"
    );
    let r = load_m_with(&leaked, &opts(&second));
    assert_eq!(
        second.report().kept,
        vec!["K".to_string()],
        "{:?}",
        second.report()
    );
    assert!(
        matches!(&r, Err(Error::Evaluation { reason, .. }) if reason == "Formula.Firewall"),
        "{r:?}"
    );
    assert!(sent.lock().unwrap().is_empty(), "refused but sent");
}

/// `steps` and the step shown, wrapped as `query.preview` wraps a query.
fn wrapped(steps: &[(String, String)], shown: &str) -> String {
    let body: Vec<String> = steps.iter().map(|(n, e)| format!("#\"{n}\" = {e}")).collect();
    format!(
        "let\n    __p =\nlet\n    {}\nin\n    #\"{shown}\"\nin\n    Table.FirstN(__p, 1001)",
        body.join(",\n    ")
    )
}

fn owned(steps: &[(&str, &str)]) -> Vec<(String, String)> {
    steps
        .iter()
        .map(|(n, e)| (n.to_string(), e.to_string()))
        .collect()
}

/// What an evaluation of `m` with the tables of `store` gives and did.
fn reused(m: &str, shared: &[(String, String)], store: &Arc<StepStore>) -> (String, StepReport) {
    let reuse = StepReuse::new(Arc::clone(store));
    let opts = SourceOptions {
        shared: shared.to_vec(),
        reuse: Some(reuse.clone()),
        ..SourceOptions::default()
    };
    (format!("{:?}", load_m_with(m, &opts)), reuse.report())
}

fn evaluated(m: &str, shared: &[(String, String)]) -> String {
    let opts = SourceOptions {
        shared: shared.to_vec(),
        ..SourceOptions::default()
    };
    format!("{:?}", load_m_with(m, &opts))
}

#[test]
fn a_renamed_or_moved_step_keeps_the_tables_below_it() {
    let base = [
        ("Source", "#table({\"a\"}, {{1}, {2}, {3}})"),
        ("Kept", "Table.SelectRows(Source, each [a] > 1)"),
        ("Side", "#table({\"s\"}, {{7}})"),
        ("Added", "Table.AddColumn(Kept, \"b\", each [a] * 2)"),
        (
            "Last",
            "Table.AddColumn(Added, \"c\", each [b] + Table.RowCount(Side))",
        ),
    ];
    let store = Arc::new(StepStore::new(64 << 20));
    let (_, first) = reused(&wrapped(&owned(&base), "Last"), &[], &store);
    assert_eq!(first.kept, Vec::<String>::new());

    // `Kept` renamed, its reader's text with it, and `Side` moved to the top: the step edited
    // below them starts from the table of the step above it
    let edited = owned(&[
        ("Side", "#table({\"s\"}, {{7}})"),
        ("Source", "#table({\"a\"}, {{1}, {2}, {3}})"),
        ("More than one", "Table.SelectRows(Source, each [a] > 1)"),
        (
            "Added",
            "Table.AddColumn(#\"More than one\", \"b\", each [a] * 2)",
        ),
        (
            "Last",
            "Table.AddColumn(Added, \"c\", each [b] - Table.RowCount(Side))",
        ),
    ]);
    let m = wrapped(&edited, "Last");
    let (r, second) = reused(&m, &[], &store);
    assert_eq!(second.evaluated, vec!["Last".to_string()], "{second:?}");
    assert!(second.kept.iter().any(|s| s == "Added"), "{second:?}");
    assert_eq!(r, evaluated(&m, &[]));
}

/// `#shared` gives a query the rest of the query never names as null, so what a step reads
/// through it changes with a step that does not read it back.
#[test]
fn a_step_reading_shared_follows_the_queries_named_elsewhere() {
    let shared = owned(&[("Q", "5")]);
    let seen = ("Seen", "#table({\"q\"}, {{#shared[Q]}})");
    let store = Arc::new(StepStore::new(64 << 20));
    let alone = wrapped(&owned(&[seen]), "Seen");
    assert_eq!(reused(&alone, &shared, &store).0, evaluated(&alone, &shared));
    let named = wrapped(
        &owned(&[seen, ("Last", "Table.AddColumn(Seen, \"n\", each Q)")]),
        "Last",
    );
    assert_ne!(evaluated(&alone, &shared), evaluated(&named, &shared));
    assert_eq!(reused(&named, &shared, &store).0, evaluated(&named, &shared));
}

/// xorshift64*: the generated queries are the same on every run.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        usize::try_from(self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 33).unwrap() % n
    }
}

/// The names steps, inner variables, fields and references draw from: the other queries' and a
/// library function's among them, so names are shadowed, captured and left unbound.
const NAMES: &[&str] = &["A", "B", "C", "D", "E", "Q1", "Q2", "Table.RowCount"];

/// A step's expression over the step or query `p`: `n` another name, `k` a number.
fn generated(kind: usize, p: &str, n: &str, k: usize) -> String {
    let (p, n) = (format!("#\"{p}\""), format!("#\"{n}\""));
    match kind {
        0 => format!("#table({{\"a\"}}, {{{{{k}}}, {{2}}, {{5}}}})"),
        1 => format!("Table.SelectRows({p}, each [a] > {k})"),
        2 => format!("Table.TransformColumns({p}, {{\"a\", each _ + {k}}})"),
        // a variable, a field or a parameter that may have a step's name
        3 => format!("Table.TransformColumns({p}, {{\"a\", each let {n} = {k} in _ + {n}}})"),
        4 => format!("#table({{\"a\"}}, {{{{[{n} = {k}, z = {n}][z]}}, {{Table.RowCount({p})}}}})"),
        5 => format!("Table.TransformColumns({p}, {{\"a\", ({n}) => {n} * {k}}})"),
        6 => format!("Table.FirstN({p}, List.Count(Table.ToRecords({n})))"),
        7 => format!("Table.SelectRows(@{p}, each [a] <> {k})"),
        8 => "#table({\"a\"}, {{if #shared[Q1] = null then 1 else 2}})".to_string(),
        9 => {
            format!("#table({{\"a\"}}, {{{{Expression.Evaluate(\"x + {k}\", [x = Table.RowCount({p})])}}}})")
        }
        10 => format!("Table.Combine({{{p}, {n}}})"),
        _ => format!("try {p} otherwise {n}"),
    }
}

#[test]
fn a_kept_table_equals_the_evaluated_one_on_generated_queries() {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15);
    let shared = owned(&[
        ("Q1", "#table({\"a\"}, {{1}, {4}})"),
        ("Q2", "Table.FirstN(Q1, 1)"),
    ]);
    let (mut kept, mut tables) = (0usize, 0usize);
    for _ in 0..60 {
        let store = Arc::new(StepStore::new(8 << 20));
        // (name, kind, the name it reads, another name, a number)
        let mut steps: Vec<(&str, usize, &str, &str, usize)> = Vec::new();
        for i in 0..5 {
            let name = NAMES[i];
            let above = if i == 0 { "Q1" } else { NAMES[r.below(i)] };
            let kind = if i == 0 { 0 } else { r.below(12) };
            steps.push((name, kind, above, NAMES[r.below(NAMES.len())], r.below(3)));
        }
        for _ in 0..10 {
            let at = r.below(steps.len());
            match r.below(5) {
                // renamed, the steps that read it with it, or not
                0 | 1 => {
                    let to = NAMES[r.below(NAMES.len())];
                    if steps.iter().all(|s| s.0 != to) {
                        let from = std::mem::replace(&mut steps[at].0, to);
                        if r.below(4) > 0 {
                            for s in &mut steps {
                                if s.2 == from {
                                    s.2 = to;
                                }
                                if s.3 == from {
                                    s.3 = to;
                                }
                            }
                        }
                    }
                }
                2 => {
                    let to = r.below(steps.len());
                    steps.swap(at, to);
                }
                3 => steps[at].4 = r.below(3),
                // another name read, often one of the other queries for the other
                _ if r.below(2) == 0 => steps[at].2 = ["Q1", "Q2"][r.below(2)],
                _ => steps[at].2 = NAMES[r.below(NAMES.len())],
            }
            let shown = steps[r.below(steps.len())].0;
            let m: Vec<(String, String)> = steps
                .iter()
                .map(|(name, kind, p, n, k)| (name.to_string(), generated(*kind, p, n, *k)))
                .collect();
            let m = wrapped(&m, shown);
            let whole = evaluated(&m, &shared);
            let (got, report) = reused(&m, &shared, &store);
            assert_eq!(got, whole, "{report:?}\n{m}");
            kept += report.kept.len();
            tables += usize::from(whole.starts_with("Ok"));
        }
    }
    // the runs compare something: many give a table, many read a kept one
    assert!(tables > 150 && kept > 150, "{tables} tables, {kept} kept");
}

/// A step whose errors are about a table, a key that matches no row of it, is kept with that table, once for all of
/// them.
#[test]
fn a_step_of_errors_about_a_table_is_kept() {
    let dir = folder(200);
    let store = Arc::new(StepStore::new(64 << 20));
    let wrong = "Table.AddColumn(Grouped, \"X\", each Grouped{[Region = \"none \" & [Region]]}[Region])";
    let query = |n: usize| {
        let last = format!(
            "Table.FromRecords(List.Transform({{0..4}}, each let d = (try Sorted{{_}}[X])[Error][Detail] in \
             [Rows = Table.RowCount(d[Table]), K = d[Key][Region], N = {n}]))"
        );
        preview(&dir, &last).replace("Table.Sort(Grouped, {{\"Region\", Order.Ascending}})", wrong)
    };
    let (opts, _) = options(&dir, &store);
    load_m_with(&query(1), &opts).unwrap();
    let (opts, again) = options(&dir, &store);
    let kept = load_m_with(&query(2), &opts).unwrap();
    let report = again.report();
    assert_eq!(report.kept, vec!["Sorted".to_string()], "{report:?}");
    let plain = SourceOptions {
        file_roots: vec![dir.to_path_buf()],
        ..SourceOptions::default()
    };
    assert_eq!(kept, load_m_with(&query(2), &plain).unwrap());
}

/// Two steps that are each a group's table keep each their own rows: a column made only to be kept is gone when the
/// next step's is made, which may take its place in memory.
#[test]
fn the_tables_of_two_groups_are_kept_apart() {
    let dir = folder(2_000);
    let store = Arc::new(StepStore::new(64 << 20));
    let query = |last: &str| {
        let steps = "All = Table.Group(Typed, {\"Region\"}, {{\"Rows\", each _, type table}}), \
                     A = All{0}[Rows], B = All{1}[Rows], C = All{2}[Rows], Grouped =";
        preview(&dir, last).replace("Grouped =", steps)
    };
    let (opts, _) = options(&dir, &store);
    let all = "Table.FromRecords({[n = Table.RowCount(A) + Table.RowCount(B) + Table.RowCount(C)]})";
    load_m_with(&query(all), &opts).unwrap();
    for (step, n) in [("A", 1), ("B", 2), ("C", 3)] {
        let last = query(&format!("Table.AddColumn({step}, \"N\", each {n})"));
        let (opts, again) = options(&dir, &store);
        let kept = load_m_with(&last, &opts).unwrap();
        assert_eq!(again.report().kept, [step], "{:?}", again.report());
        let plain = SourceOptions {
            file_roots: vec![dir.to_path_buf()],
            ..SourceOptions::default()
        };
        assert_eq!(kept, load_m_with(&last, &plain).unwrap(), "{step}");
    }
}
