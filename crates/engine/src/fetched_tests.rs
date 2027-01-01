use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

use bicraft_postgres::fake::{self, FakeServer, Reply, Script};
use bicraft_postgres::types::oid;
use bicraft_postgres::{Settings, sql, tls};
use serde_json::{Value, json};

use crate::Session;
use crate::refresh_pbix::tests::table_files;
use crate::tempdir::TempDir;

const PASSWORD: &str = "s3cret!";
const ROWS: i64 = 3_000;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The cells of row `i` of `public.sales` and `public.old`: texts that are stored as one, both zeros, blanks, amounts
/// that no double tells apart, each kind of column.
fn cells(i: i64, version: i64) -> Vec<Option<String>> {
    let names = ["Ab", "ab", "AB ", "é", "e", "", "Zz"];
    let name = match i % 9 {
        8 => None,
        n => Some(names.get(n as usize).map_or(format!("n{i}"), |t| t.to_string())),
    };
    let real = match i % 5 {
        0 => "0".to_string(),
        1 => "-0".to_string(),
        n => format!("{}.5", n * i),
    };
    vec![
        Some((i * 7_919_919).to_string()),
        name,
        Some(real),
        (i % 11 != 0).then(|| format!("{}.{:04}", 90_000_000_000_000i64 + i / 3, i % 7)),
        Some(format!("20{:02}-0{}-11", i % 30, 1 + i % 9)),
        Some(if i % 2 == 0 { "t" } else { "f" }.into()),
        Some((i % 40 * version).to_string()),
    ]
}

/// The columns and rows of `public.wide`, whose numbers are all different: over 1 MiB a column, the least a refresh sets aside.
const WIDE: i64 = 24;
const WIDE_ROWS: i64 = 160_000;

/// The number in row `i` of column `c` of `public.wide`: seven bytes that no compressor makes shorter.
fn number(i: i64, c: i64) -> i64 {
    // (the steps of splitmix64)
    let mut z = ((i * WIDE + c + 1) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    ((z ^ (z >> 31)) >> 8) as i64
}

const COLUMNS: [(&str, u32); 7] = [
    ("id", oid::INT8),
    ("name", oid::TEXT),
    ("x", oid::FLOAT8),
    ("amount", oid::NUMERIC),
    ("day", oid::DATE),
    ("open", oid::BOOL),
    ("qty", oid::INT4),
];

/// A database of two tables alike, whose `qty` is what its version makes it.
struct Database {
    srv: FakeServer,
    version: Arc<AtomicI64>,
    fails: Arc<AtomicBool>,
}

impl Database {
    fn start() -> Self {
        let version = Arc::new(AtomicI64::new(1));
        let fails = Arc::new(AtomicBool::new(false));
        let (now, failing) = (Arc::clone(&version), Arc::clone(&fails));
        let answer = move |q: &str| {
            if q == sql::OBJECTS {
                let columns = ["nspname", "relname", "relkind"].map(|n| (n, oid::TEXT));
                let of = |t| [Some("public"), Some(t), Some("r")];
                return Reply::rows(&columns, &[&of("old"), &of("sales"), &of("wide")]);
            }
            if q.contains("\"wide\"") {
                let rows = if q.ends_with("LIMIT 0") { 0 } else { WIDE_ROWS };
                let cell = |i: i64, c: i64| Some(number(i, c).to_string());
                return Reply::Rows {
                    columns: (0..WIDE).map(|c| (format!("c{c}"), oid::INT8)).collect(),
                    rows: (0..rows)
                        .map(|i| (0..WIDE).map(|c| cell(i, c)).collect())
                        .collect(),
                };
            }
            let rows = if q.ends_with("LIMIT 0") { 0 } else { ROWS };
            if rows > 0 && failing.load(Ordering::SeqCst) {
                return Reply::Error("57014".into(), "stopped by the test".into());
            }
            let first = if q.contains("\"old\"") { ROWS } else { 0 };
            Reply::Rows {
                columns: COLUMNS.iter().map(|(n, t)| (n.to_string(), *t)).collect(),
                rows: (first..first + rows)
                    .map(|i| cells(i, now.load(Ordering::SeqCst)))
                    .collect(),
            }
        };
        let srv = fake::start(Script::new("reader", PASSWORD, Arc::new(answer))).unwrap();
        Database { srv, version, fails }
    }

    fn query(&self, table: &str) -> String {
        format!(
            "let S = PostgreSQL.Database(\"{}\", \"shop\"), T = S{{[Schema=\"public\",Item=\"{table}\"]}}[Data] in T",
            self.srv.server()
        )
    }

    /// A model in no file, signed in to the database, whose table `Sales` has its columns and no row.
    fn session(&self) -> Session {
        let mut s = Session::new();
        s.pg_settings = Some(Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..Settings::default()
        });
        run(&mut s, "model.new", json!({"name": "Shop", "culture": "en-US"}));
        run(&mut s, "report.new", json!({}));
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "postgresql", "server": self.srv.server(), "user": "reader", "password": PASSWORD}),
        );
        run(&mut s, "table.import", self.import("Sales", false));
        s
    }

    fn import(&self, name: &str, load: bool) -> Value {
        json!({"name": name, "m": self.query("sales"), "allow_connectors": ["postgresql"], "load": load})
    }

    /// Statements that read rows.
    fn reads(&self) -> usize {
        let seen = self.srv.seen();
        seen.prepared.iter().filter(|q| !q.ends_with("LIMIT 0")).count()
    }
}

fn refresh() -> Value {
    json!({"allow_connectors": ["postgresql"]})
}

/// What a session says of each row of `Sales`, whose columns have these names.
fn told(s: &mut Session, table: &str, columns: &[&str]) -> Value {
    let listed: Vec<String> = columns
        .iter()
        .map(|c| format!("\"{c}\", '{table}'[{c}]"))
        .collect();
    let q = format!(
        "EVALUATE SELECTCOLUMNS('{table}', {}) ORDER BY [{}]",
        listed.join(", "),
        columns[0]
    );
    run(s, "dax.evaluate", json!({"query": q, "max_rows": 100_000}))["results"][0]["rows"].clone()
}

fn total(s: &mut Session) -> Value {
    let q = "EVALUATE ROW(\"q\", SUM(Sales[qty]), \"n\", COUNTROWS(Sales))";
    run(s, "dax.evaluate", json!({"query": q}))["results"][0]["rows"][0].clone()
}

const NAMES: [&str; 7] = ["id", "name", "x", "amount", "day", "open", "qty"];

/// The files of `Sales`, whatever the numbers its table and columns have there.
fn stored(path: &Path) -> Vec<(String, Vec<u8>)> {
    let named = |p: String| p.replace(|c: char| c.is_ascii_digit(), "");
    let mut files: Vec<_> = table_files(path, "Sales")
        .into_iter()
        .map(|(p, b)| (named(p), b))
        .collect();
    files.sort();
    files
}

/// The rows of `Sales` in a file made the other way: written without rows, then refreshed.
fn by_file(db: &Database, s: &mut Session, path: &Path) {
    run(s, "file.save_as", json!({"path": path, "empty_tables": true}));
    let out = run(s, "model.refresh", refresh());
    assert_eq!(out["format"], "pbix", "{out}");
    assert!(db.reads() > 0);
}

/// G854: the rows a refresh reads for a model in no file answer questions where they are, the same as those of a file, and the
/// database is asked for them once; another refresh reads them again.
#[test]
fn rows_of_a_database_answer_without_a_file() {
    let db = Database::start();
    let dir = TempDir::new("fetched");
    let mut s = db.session();
    let before = s.execute("dax.evaluate", &json!({"query": "EVALUATE Sales"}));
    assert!(before.is_err(), "no row was read yet");
    let begun = db.reads();
    // (Refresh is offered for it, not for a model that reads nothing)
    let offered = |s: &Session| crate::command_ui::Need::Refreshable.met(s);
    let mut empty = Session::new();
    run(&mut empty, "model.new", json!({"name": "Empty"}));
    assert_eq!((offered(&s), offered(&empty)), (true, false));
    let out = run(&mut s, "model.refresh", refresh());
    assert_eq!(out["tables"][0]["rows"], ROWS, "{out}");
    let rows = told(&mut s, "Sales", &NAMES);
    let first = total(&mut s);
    run(&mut s, "dax.clear_cache", json!({}));
    assert_eq!(total(&mut s), first);
    assert_eq!(told(&mut s, "Sales", &NAMES), rows);
    assert_eq!(db.reads() - begun, 1, "asked once");

    let mut other = db.session();
    by_file(&db, &mut other, &dir.path().join("other.pbix"));
    assert_eq!(told(&mut other, "Sales", &NAMES), rows);

    db.version.store(3, Ordering::SeqCst);
    assert_eq!(total(&mut s), first);
    run(&mut s, "model.refresh", refresh());
    let now = total(&mut s);
    assert_eq!(now["[q]"].as_f64().unwrap(), first["[q]"].as_f64().unwrap() * 3.0);
}

/// G854: a save writes the rows held as reading them into the file does, byte for byte, whether questions read them before,
/// from one partition or two; the file has them from then on.
#[test]
fn a_save_writes_the_rows_held_as_a_refresh_of_the_file_does() {
    let db = Database::start();
    let dir = TempDir::new("fetched-save");
    for parts in [1, 2] {
        let prepared = || {
            let mut s = db.session();
            if parts == 2 {
                let m = s.model.as_mut().unwrap();
                let t = m.table_mut("Sales").unwrap();
                let mut p = t.partitions[0].clone();
                p.name = "old".into();
                p.expression = Some(db.query("old"));
                t.partitions.push(p);
                s.revision += 1;
            }
            s
        };
        let path = dir.path().join(format!("file{parts}.pbix"));
        by_file(&db, &mut prepared(), &path);
        let want = stored(&path);
        assert!(want.len() > NAMES.len());
        for asked in [false, true] {
            let mut s = prepared();
            run(&mut s, "model.refresh", refresh());
            let rows = asked.then(|| {
                let rows = told(&mut s, "Sales", &NAMES);
                // (each column is ready then, no longer as it was read)
                run(&mut s, "dax.clear_cache", json!({}));
                rows
            });
            let path = dir.path().join(format!("held{parts}{asked}.pbix"));
            let reads = db.reads();
            run(&mut s, "file.save_as", json!({"path": path}));
            assert_eq!(db.reads(), reads, "the database is not asked again");
            let got = stored(&path);
            for ((a, x), (b, y)) in want.iter().zip(&got) {
                assert!(a == b && x == y, "{a} and {b}, {parts} partitions, asked {asked}");
            }
            assert_eq!(want.len(), got.len());
            assert!(s.read_rows.fetched.is_empty(), "the file has them");
            let mut back = Session::new();
            run(&mut back, "file.open", json!({"path": path}));
            assert_eq!(total(&mut back)["[n]"], ROWS * parts);
            if let Some(rows) = rows {
                assert_eq!(told(&mut back, "Sales", &NAMES), rows);
            }
        }
    }
}

/// G854: new names, a measure, a calculated column and an undo keep the rows held; another query does not have them.
#[test]
fn rows_held_follow_the_names_of_their_table() {
    let db = Database::start();
    let mut s = db.session();
    run(&mut s, "model.refresh", refresh());
    let reads = db.reads();
    let rows = told(&mut s, "Sales", &["id", "qty"]);
    run(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "qty", "new_name": "Pieces"}),
    );
    run(
        &mut s,
        "table.rename",
        json!({"name": "Sales", "new_name": "Orders"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Orders", "name": "Twice", "data_type": "int64", "expression": "Orders[Pieces] * 2"}),
    );
    let renamed = told(&mut s, "Orders", &["id", "Pieces", "Twice"]);
    for (a, b) in rows.as_array().unwrap().iter().zip(renamed.as_array().unwrap()) {
        assert_eq!((&a["[id]"], &a["[qty]"]), (&b["[id]"], &b["[Pieces]"]));
        assert_eq!(b["[Twice]"].as_i64().unwrap(), 2 * a["[qty]"].as_i64().unwrap());
    }
    for _ in 0..3 {
        run(&mut s, "edit.undo", json!({}));
    }
    assert_eq!(told(&mut s, "Sales", &["id", "qty"]), rows);
    assert_eq!(db.reads(), reads);
    s.model.as_mut().unwrap().table_mut("Sales").unwrap().partitions[0].expression = Some(db.query("old"));
    s.revision += 1;
    let other = s.execute("dax.evaluate", &json!({"query": "EVALUATE Sales"}));
    assert!(other.is_err(), "rows of another query");
}

/// G854: `table.import` with `load` has its rows at once; one that fails leaves the model and the rows there were.
#[test]
fn an_import_loads_its_rows_or_leaves_everything() {
    let db = Database::start();
    let mut s = db.session();
    let out = run(&mut s, "table.import", db.import("More", true));
    assert_eq!((&out["rows"], &out["held"]), (&json!(ROWS), &json!(true)));
    let q = json!({"query": "EVALUATE ROW(\"n\", COUNTROWS(More))"});
    assert_eq!(
        run(&mut s, "dax.evaluate", q.clone())["results"][0]["rows"][0]["[n]"],
        ROWS
    );
    db.fails.store(true, Ordering::SeqCst);
    let failed = s.execute("table.import", &db.import("Third", true)).unwrap_err();
    assert!(failed.contains("stopped by the test"), "{failed}");
    assert!(s.model.as_ref().unwrap().table("Third").is_none());
    assert!(s.execute("model.refresh", &refresh()).is_err());
    assert_eq!(
        run(&mut s, "dax.evaluate", q)["results"][0]["rows"][0]["[n]"],
        ROWS
    );
    // another model has none of them
    run(&mut s, "model.new", json!({"name": "Other"}));
    assert!(s.read_rows.fetched.is_empty());
}

/// G854: rows that do not fit in the memory limit are refused, with the way that takes them by a file; those held are counted.
#[test]
fn rows_past_the_memory_limit_are_told_and_not_held() {
    let db = Database::start();
    let mut s = db.session();
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    pool.set_limit(Some(64 << 20));
    s.preview.set_memory_pool(pool);
    run(&mut s, "model.refresh", refresh());
    let held = pool.stats().used;
    assert!(held > ROWS as usize, "{held}");
    run(&mut s, "model.new", json!({"name": "Other"}));
    assert_eq!(pool.stats().used, 0);
    pool.set_limit(Some(held / 2));
    run(&mut s, "table.import", db.import("Sales", false));
    let why = s.execute("model.refresh", &refresh()).unwrap_err();
    assert!(
        why.contains("BICRAFT_MEMORY_LIMIT") && why.contains("empty_tables"),
        "{why}"
    );
    assert!(s.read_rows.fetched.is_empty());
    assert_eq!(pool.stats().used, 0);
}

/// G854: a project's new table answers from the rows a refresh with `hold` read, no file of them there; its save writes them where a
/// refresh does, and another session has them. A table the project has rows of is refreshed in its file.
#[test]
fn a_project_holds_the_rows_of_a_new_table_until_its_save() {
    let db = Database::start();
    let dir = TempDir::new("fetched-project");
    let path = dir.path().join("shop.pbip");
    let mut s = db.session();
    run(&mut s, "file.save_as", json!({"path": path}));
    let file = crate::refresh::snapshot_path(match &s.source {
        Some(crate::Source::Project { project, .. }) => project,
        _ => panic!("no project"),
    });
    let file = file.unwrap();
    let hold = json!({"allow_connectors": ["postgresql"], "tables": ["Sales"], "hold": true});
    let out = run(&mut s, "model.refresh", hold.clone());
    assert_eq!(
        (&out["held"], &out["tables"][0]["rows"]),
        (&json!(true), &json!(ROWS))
    );
    assert!(!file.exists());
    let state = run(&mut s, "model.data_state", json!({}));
    assert_eq!(state["tables"][0]["state"], "held", "{state}");
    assert_eq!((&state["missing"], &state["stale"]), (&json!([]), &json!([])));
    let rows = told(&mut s, "Sales", &NAMES);
    let reads = db.reads();
    run(&mut s, "file.save", json!({}));
    assert_eq!(db.reads(), reads);
    assert!(file.exists() && s.read_rows.fetched.is_empty());
    assert_eq!(told(&mut s, "Sales", &NAMES), rows);
    let mut other = Session::new();
    run(&mut other, "file.open", json!({"path": path}));
    assert_eq!(told(&mut other, "Sales", &NAMES), rows);
    let out = run(&mut s, "model.refresh", hold);
    assert_eq!(out["written"], true, "{out}");
    // a report never saved has its rows in the project it is saved as; a template has none, and they stay held
    let mut s = db.session();
    run(&mut s, "model.refresh", refresh());
    let first = total(&mut s);
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.path().join("shop.pbit")}),
    );
    assert_eq!(total(&mut s), first);
    let path = dir.path().join("other.pbip");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut other = Session::new();
    run(&mut other, "file.open", json!({"path": path}));
    assert_eq!(told(&mut other, "Sales", &NAMES), rows);
}

/// G618: a PBIX's new table answers at once too, and the save writes its rows beside the others without asking the
/// source; a table the file has is refreshed there.
#[test]
fn a_pbix_holds_the_rows_of_a_new_table_until_its_save() {
    let db = Database::start();
    let dir = TempDir::new("fetched-pbix-new");
    let path = dir.path().join("shop.pbix");
    let mut s = db.session();
    run(&mut s, "model.refresh", refresh());
    run(&mut s, "file.save_as", json!({"path": path}));
    let first = told(&mut s, "Sales", &NAMES);
    let more = json!({"name": "More", "m": db.query("old"), "allow_connectors": ["postgresql"]});
    run(&mut s, "table.import", more);
    let bytes = std::fs::read(&path).unwrap();
    let hold = |t: &str| json!({"allow_connectors": ["postgresql"], "tables": [t], "hold": true});
    let out = run(&mut s, "model.refresh", hold("More"));
    assert_eq!(out["held"], true, "{out}");
    let held = told(&mut s, "More", &NAMES);
    assert_ne!(held, first);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "nothing is written before the save"
    );
    let reads = db.reads();
    run(&mut s, "file.save", json!({}));
    assert_eq!(db.reads(), reads);
    let mut other = Session::new();
    run(&mut other, "file.open", json!({"path": path}));
    assert_eq!(told(&mut other, "More", &NAMES), held);
    assert_eq!(told(&mut other, "Sales", &NAMES), first);
    let out = run(&mut s, "model.refresh", hold("Sales"));
    assert_eq!(out["written"], true, "{out}");
}

/// Runs `id`, cancelled once it says that it loads the table `at`.
fn cancelled_at(s: &mut Session, at: &'static str, id: &str, params: &Value) -> Result<Value, String> {
    let flag = Arc::new(AtomicBool::new(false));
    let raised = Arc::clone(&flag);
    s.set_writing(move |now| {
        if now == crate::Writing::Loading(at) {
            raised.store(true, Ordering::SeqCst);
        }
    });
    let out = s.execute_with_cancel(id, params, Some(Arc::clone(&flag)));
    s.set_writing(|_| ());
    assert!(flag.load(Ordering::SeqCst), "{id} loads {at}");
    out
}

/// G854, G1103: a load of rows to be held stops when it is cancelled and leaves those there were, an import too.
#[test]
fn a_cancelled_load_leaves_the_rows_held() {
    let db = Database::start();
    let mut s = db.session();
    run(&mut s, "model.refresh", refresh());
    let first = total(&mut s);
    db.version.store(3, Ordering::SeqCst);
    let why = cancelled_at(&mut s, "Sales", "model.refresh", &refresh()).unwrap_err();
    assert!(why.contains(crate::CANCELLED), "{why}");
    let why = cancelled_at(&mut s, "More", "table.import", &db.import("More", true)).unwrap_err();
    assert!(why.contains(crate::CANCELLED), "{why}");
    assert!(s.model.as_ref().unwrap().table("More").is_none());
    assert_eq!(total(&mut s), first);
}

/// G854, G1103: cancelled while the rows held are written after the project was saved, a save says that they are held still, and the
/// next one writes them; the writing of those rows that a refresh begins with does not keep it from being cancelled.
#[test]
fn the_rows_held_stay_when_their_writing_is_cancelled() {
    let db = Database::start();
    let dir = TempDir::new("fetched-cancelled");
    let path = dir.path().join("shop.pbip");
    let mut s = db.session();
    run(&mut s, "file.save_as", json!({"path": path}));
    let hold = json!({"allow_connectors": ["postgresql"], "tables": ["Sales"], "hold": true});
    run(&mut s, "model.refresh", hold);
    let first = total(&mut s);
    let out = cancelled_at(&mut s, "Sales", "file.save", &json!({})).unwrap();
    let said = out["warnings"].to_string();
    assert!(
        said.contains("held in memory") && said.contains(crate::CANCELLED),
        "{out}"
    );
    assert!(!s.read_rows.fetched.is_empty());
    assert_eq!(total(&mut s), first);

    let more = json!({"name": "More", "m": db.query("old"), "allow_connectors": ["postgresql"]});
    run(&mut s, "table.import", more);
    let one = json!({"allow_connectors": ["postgresql"], "tables": ["More"]});
    let why = cancelled_at(&mut s, "More", "model.refresh", &one).unwrap_err();
    assert!(why.contains(crate::CANCELLED), "{why}");
    assert_eq!(total(&mut s), first);

    run(&mut s, "file.save", json!({}));
    let mut other = Session::new();
    run(&mut other, "file.open", json!({"path": path}));
    assert_eq!(total(&mut other), first);
}

/// G854: a save of the rows held makes its own of some columns at a time: it takes less beside them than they do. One column
/// sorted by another is written with it.
#[test]
fn a_save_of_the_rows_held_does_not_hold_them_twice() {
    let db = Database::start();
    let dir = TempDir::new("fetched-turns");
    let pool: &'static bicraft_mem::Pool = Box::leak(Box::new(bicraft_mem::Pool::new()));
    pool.set_limit(Some(1 << 30));
    let mut s = db.session();
    s.preview.set_memory_pool(pool);
    let path = dir.path().join("wide.pbix");
    // (into a file that is there: what is saved is then counted in the session's pool)
    run(
        &mut s,
        "file.save_as",
        json!({"path": path, "empty_tables": true}),
    );
    let wide = json!({"name": "Wide", "m": db.query("wide"), "allow_connectors": ["postgresql"]});
    run(&mut s, "table.import", wide);
    let sorted = json!({"table": "Wide", "name": "c1", "sort_by_column": "c20"});
    run(&mut s, "column.set", sorted);
    let hold = json!({"allow_connectors": ["postgresql"], "tables": ["Wide"], "hold": true});
    run(&mut s, "model.refresh", hold);
    let held = pool.stats().used;
    // (no room for all of them a second time, eight bytes a number)
    let again = usize::try_from(WIDE * WIDE_ROWS * 8).unwrap();
    pool.set_limit(Some(held + again / 4 * 3));
    run(&mut s, "file.save", json!({}));
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path}));
    let there = |c: i64| format!("COUNTROWS(FILTER(Wide, Wide[c{c}] = {}))", number(c * 1_000, c));
    let q = format!(
        "EVALUATE ROW(\"n\", COUNTROWS(Wide), \"c1\", {}, \"c23\", {})",
        there(1),
        there(23)
    );
    let got = run(&mut back, "dax.evaluate", json!({"query": q}))["results"][0]["rows"][0].clone();
    assert_eq!(got, json!({"[n]": WIDE_ROWS, "[c1]": 1, "[c23]": 1}));
}

/// G438: a temporary folder that is in memory frees none, and the save and the refresh that put rows there say so.
#[test]
#[cfg(target_os = "linux")]
fn a_temporary_folder_in_memory_is_told() {
    let shared = Path::new("/dev/shm");
    if !bicraft_env::aside::is_in_memory(shared) {
        eprintln!("not run: no folder in memory here");
        return;
    }
    let db = Database::start();
    let dir = TempDir::new("fetched-told");
    for (format, folder) in [
        ("pbix", shared),
        ("pbix", dir.path()),
        ("pbip", shared),
        ("pbip", dir.path()),
    ] {
        crate::preview::memory::TEST_SPILL_DIR.with(|d| *d.borrow_mut() = Some(folder.to_path_buf()));
        let mut s = db.session();
        run(&mut s, "table.remove", json!({"name": "Sales"}));
        let path = dir.path().join(format!("{}.{format}", folder == shared));
        run(&mut s, "file.save_as", json!({"path": path}));
        let wide = json!({"name": "Wide", "m": db.query("wide"), "allow_connectors": ["postgresql"]});
        run(&mut s, "table.import", wide);
        let refresh =
            |hold: bool| json!({"allow_connectors": ["postgresql"], "tables": ["Wide"], "hold": hold});
        run(&mut s, "model.refresh", refresh(true));
        let saved = run(&mut s, "file.save", json!({}));
        let refreshed = run(&mut s, "model.refresh", refresh(false));
        for (what, out) in [("refresh", refreshed), ("save", saved)] {
            let told = out["warnings"].to_string().contains("BICRAFT_SPILL_DIR");
            // (a folder of temporary files may itself be in memory where the tests run)
            assert_eq!(
                told,
                bicraft_env::aside::is_in_memory(folder),
                "{format}, {what}, {}: {out}",
                folder.display()
            );
        }
    }
    crate::preview::memory::TEST_SPILL_DIR.with(|d| *d.borrow_mut() = None);
}
