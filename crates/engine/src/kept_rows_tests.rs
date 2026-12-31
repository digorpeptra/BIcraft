//! The rows a PBIX gets from a project that keeps some (kept_rows.rs, gaps G638 and G644), its database a
//! scripted fake server whose rows change: orders of refreshes, edits, saves and Desktop's own writes
//! against a model of which rows are the newest, then the tables of several partitions.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, SystemTime};

use bicraft_postgres::fake::{self, FakeServer, Reply, Script};
use bicraft_postgres::types::oid;
use bicraft_postgres::{Settings, sql, tls};
use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

const PASSWORD: &str = "s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The one value of a query.
fn value(s: &mut Session, query: &str) -> Value {
    let v = run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE ROW(\"x\", {query})")}),
    );
    v["results"][0]["rows"][0]["[x]"].clone()
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    s
}

/// A database of the tables `a` and `b`, one row each: `qty` is the version the source has now.
struct Database {
    srv: FakeServer,
    version: Arc<AtomicI64>,
}

impl Database {
    fn start() -> Self {
        let version = Arc::new(AtomicI64::new(1));
        let now = Arc::clone(&version);
        let answer = move |q: &str| {
            if q == sql::OBJECTS {
                let columns = [
                    ("nspname", oid::NAME),
                    ("relname", oid::NAME),
                    ("relkind", oid::TEXT),
                ];
                let of = |t| [Some("public"), Some(t), Some("r")];
                return Reply::rows(&columns, &[&of("a"), &of("b")]);
            }
            let qty = now.load(Ordering::SeqCst).to_string();
            Reply::rows(
                &[("id", oid::INT4), ("qty", oid::INT8)],
                &[&[Some("1"), Some(qty.as_str())]],
            )
        };
        let srv = fake::start(Script::new("reader", PASSWORD, Arc::new(answer))).unwrap();
        Self { srv, version }
    }

    /// The query of table `t`; `timeout` makes another one of it.
    fn query(&self, t: &str, timeout: u32) -> String {
        format!(
            "let Source = PostgreSQL.Database(\"{}\", \"shop\", [CommandTimeout = #duration(0, 0, 0, {timeout})]), \
             T = Source{{[Schema=\"public\",Item=\"{t}\"]}}[Data] in T",
            self.srv.server()
        )
    }

    fn sign_in(&self, s: &mut Session) {
        s.pg_settings = Some(Settings {
            extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..Settings::default()
        });
        run(
            s,
            "source.credentials",
            json!({"kind": "postgresql", "server": self.srv.server(), "user": "reader", "password": PASSWORD}),
        );
    }

    fn refresh(&self, s: &mut Session, tables: Option<&str>) -> Value {
        self.sign_in(s);
        let mut p = json!({"allow_connectors": ["postgresql"]});
        if let Some(t) = tables {
            p["tables"] = json!([t]);
        }
        run(s, "model.refresh", p)
    }

    /// A project of both tables, with a column and a table computed from `A`.
    fn project(&self, dir: &TempDir) -> PathBuf {
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        self.sign_in(&mut s);
        run(
            &mut s,
            "source.load",
            json!({"tables": [{"name": "A", "m": self.query("a", 60)}, {"name": "B", "m": self.query("b", 60)}],
                   "allow_connectors": ["postgresql"]}),
        );
        run(
            &mut s,
            "column.add",
            json!({"table": "A", "name": "Times", "data_type": "int64", "expression": "A[qty] * 2"}),
        );
        let path = dir.join("Shop.pbip");
        run(&mut s, "file.save_as", json!({"path": path}));
        self.calculated(&mut s, "Total", "ROW(\"sum\", SUM(A[qty]))");
        // one whose columns the files list, as those of a table Desktop computed
        run(
            &mut s,
            "table.import",
            json!({"name": "Summed", "dax": "ROW(\"s\", 1)"}),
        );
        let own = s.model.as_mut().unwrap().table_mut("Summed").unwrap();
        own.partitions[0].expression = Some("ROW(\"s\", SUM(A[qty]))".into());
        s.dirty = true;
        s.revision += 1;
        run(&mut s, "file.save", json!({}));
        path
    }

    /// Adds a calculated table to the project open, which is left saved and without rows.
    fn calculated(&self, s: &mut Session, name: &str, dax: &str) {
        self.refresh(s, None);
        let source = json!({"source_type": "calculated", "expression": dax});
        run(s, "table.add", json!({"name": name, "partition": source}));
        run(s, "file.save", json!({}));
        run(s, "model.forget_data", json!({}));
    }
}

fn kept_file(project: &Path) -> PathBuf {
    project.with_file_name("Shop.SemanticModel/.pbi/bicraft-data.bin")
}

fn cache_file(project: &Path) -> PathBuf {
    project.with_file_name("Shop.SemanticModel/.pbi/cache.abf")
}

/// Gives `file` a time of its own, `n` seconds after a fixed one.
fn at(file: &Path, n: u64) {
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + n);
    let f = std::fs::File::options().write(true).open(file).unwrap();
    f.set_modified(time).unwrap();
}

/// What Desktop does when it refreshes and saves the project: a `cache.abf` of the rows `db` has now,
/// under the definition the files have.
fn desktop_refreshes(db: &Database, project: &Path) {
    let dir = TempDir::new("engine-kept-rows-desktop");
    let copy = dir.join("Shop.pbip");
    run(
        &mut open(project),
        "file.save_as",
        json!({"path": copy, "cache": false}),
    );
    let mut s = open(&copy);
    db.refresh(&mut s, None);
    run(&mut s, "file.save_as", json!({"path": dir.join("Shop.pbix")}));
    let other = dir.join("again/Shop.pbip");
    run(&mut s, "file.save_as", json!({"path": other}));
    std::fs::create_dir_all(cache_file(project).parent().unwrap()).unwrap();
    std::fs::copy(cache_file(&other), cache_file(project)).unwrap();
}

struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// The rows read for a table: the source's version, by which query.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Read {
    version: i64,
    query: u32,
}

/// What the files hold, as a user would reckon it.
#[derive(Debug, Default)]
struct Files {
    kept: Option<[Option<Read>; 2]>,
    cache: Option<[Read; 2]>,
    kept_is_newer: bool,
}

impl Files {
    /// The rows a PBIX must have for table `t`, whose query is `query`; `None`: they must be asked for.
    fn newest(&self, t: usize, query: u32) -> Option<Read> {
        let same = |r: &Read| r.query == query;
        let kept = self.kept.and_then(|k| k[t]).filter(same);
        let cache = self.cache.map(|c| c[t]).filter(same);
        if self.kept_is_newer {
            kept.or(cache)
        } else {
            cache.or(kept)
        }
    }
}

/// The one value of a query, with the tables the answer says have older rows; or why there is none.
fn told(s: &mut Session, query: &str) -> Result<(Value, String), String> {
    let v = s.execute(
        "dax.evaluate",
        &json!({"query": format!("EVALUATE ROW(\"x\", {query})")}),
    )?;
    let older = v["older_rows"].to_string();
    assert_eq!(v["older_rows"].is_array(), v["warnings"].is_array(), "{v}");
    Ok((v["results"][0]["rows"][0]["[x]"].clone(), older))
}

/// Random orders of refreshes, edits, saves and Desktop's writes: the open project shows, and the PBIX saved
/// has, for each table, the newest rows its present query gave, computed columns and tables follow them, and
/// the database is not asked. When it would have to be, the save is refused with what to do, and the
/// project shows nothing or says that the rows are older.
#[test]
fn a_pbix_has_the_newest_rows_known_in_any_order_of_events() {
    let (mut saved, mut from_cache, mut refused) = (0, 0, 0);
    for seed in 1..=8u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let db = Database::start();
        let dir = TempDir::new("engine-kept-rows");
        let project = db.project(&dir);
        let mut s = open(&project);
        let mut files = Files::default();
        let mut query = [60u32; 2];
        let (mut factor, mut name) = (2, "qty".to_string());
        let mut said = Vec::new();
        for step in 0..14u64 {
            let t = usize::from(dice.roll(2) == 1);
            let table = ["A", "B"][t];
            let version = db.version.load(Ordering::SeqCst);
            let read = |t: usize| Read {
                version,
                query: query[t],
            };
            match dice.roll(9) {
                0 | 1 => {
                    db.version.fetch_add(1, Ordering::SeqCst);
                    db.refresh(&mut s, None);
                    let now = [0, 1].map(|t| {
                        Some(Read {
                            version: version + 1,
                            ..read(t)
                        })
                    });
                    files.kept = Some(now);
                    files.kept_is_newer = true;
                    at(&kept_file(&project), step);
                    said.push("refresh".to_string());
                }
                2 | 3 => {
                    db.version.fetch_add(1, Ordering::SeqCst);
                    db.refresh(&mut s, Some(table));
                    // the other table keeps the rows read for it that the cache does not have
                    let before = files.kept.unwrap_or_default();
                    let cached = |t: usize| {
                        !files.kept_is_newer && files.cache.is_some_and(|c| c[t].query == query[t])
                    };
                    let mut now = [0, 1].map(|t| before[t].filter(|r| r.query == query[t] && !cached(t)));
                    now[t] = Some(Read {
                        version: version + 1,
                        ..read(t)
                    });
                    files.kept = Some(now);
                    files.kept_is_newer = true;
                    at(&kept_file(&project), step);
                    said.push(format!("refresh {table}"));
                }
                4 => {
                    query[t] += 1;
                    // (the text alone: Close & Apply would read the database)
                    let m = db.query(["a", "b"][t], query[t]);
                    let model = s.model.as_mut().unwrap();
                    let own = model.tables.iter_mut().find(|x| x.name == table).unwrap();
                    own.partitions[0].expression = Some(m);
                    s.dirty = true;
                    s.revision += 1;
                    run(&mut s, "file.save", json!({}));
                    said.push(format!("another query of {table}"));
                }
                5 => {
                    factor += 1;
                    let e = format!("A[{name}] * {factor}");
                    run(
                        &mut s,
                        "column.set",
                        json!({"table": "A", "name": "Times", "expression": e}),
                    );
                    said.push(format!("times {factor}"));
                }
                6 => {
                    let new = format!("qty{step}");
                    run(
                        &mut s,
                        "column.rename",
                        json!({"table": "A", "name": name, "new_name": new}),
                    );
                    name = new;
                    said.push(format!("renamed {name}"));
                }
                7 => {
                    run(&mut s, "file.save", json!({}));
                    s = open(&project);
                    said.push("reopened".into());
                }
                _ => {
                    db.version.fetch_add(1, Ordering::SeqCst);
                    run(&mut s, "file.save", json!({}));
                    desktop_refreshes(&db, &project);
                    files.cache = Some([0, 1].map(|t| Read {
                        version: version + 1,
                        ..read(t)
                    }));
                    files.kept_is_newer = false;
                    at(&cache_file(&project), step);
                    s = open(&project);
                    said.push("Desktop refreshed".into());
                }
            }
            let at = format!("seed {seed}: {said:?}\n{files:?}");
            let want = [0, 1].map(|t| files.newest(t, query[t]));
            let to = dir.join("out.pbix");
            let asked = db.srv.seen().logins.len();
            let sums = [format!("SUM(A[{name}])"), "SUM(B[qty])".to_string()];
            let shows = |s: &mut Session, of: &str| {
                for (t, table) in ["A", "B"].into_iter().enumerate() {
                    match (want[t], told(s, &sums[t])) {
                        (Some(r), got) => assert_eq!(got.map(|g| g.0), Ok(r.version.into()), "{of} {at}"),
                        (None, Ok((_, older))) => assert!(older.contains(table), "{of} {at}: {older}"),
                        (None, Err(_)) => {}
                    }
                }
                if let Some(a) = want[0] {
                    assert_eq!(value(s, "SUM(A[Times])"), a.version * factor, "{of} {at}");
                    assert_eq!(value(s, "SUM(Summed[s])"), a.version, "{of} {at}");
                }
            };
            shows(&mut s, "in the session");
            // edits not saved yet go with the file, in a session of its own
            run(&mut s, "file.save", json!({}));
            shows(&mut s, "saved");
            shows(&mut open(&project), "opened again");
            // another project has them too, in the file Desktop reads
            if step % 5 == 0 && files.cache.is_some() && want.iter().all(Option::is_some) {
                let copy = dir.join(format!("copy{step}/Shop.pbip"));
                run(&mut open(&project), "file.save_as", json!({"path": copy}));
                shows(&mut open(&copy), "saved as another project");
                let _ = std::fs::remove_file(kept_file(&copy));
                shows(&mut open(&copy), "in the cache of another project");
            }
            assert_eq!(db.srv.seen().logins.len(), asked, "{at}");
            let out = open(&project).execute("file.save_as", &json!({"path": to, "overwrite": true}));
            assert_eq!(db.srv.seen().logins.len(), asked, "{at}");
            let [Some(a), Some(b)] = want else {
                let e = out.expect_err(&at);
                assert!(e.starts_with("refresh the report first"), "{at}\n{e}");
                refused += 1;
                continue;
            };
            let out = out.unwrap_or_else(|e| panic!("{at}\n{e}"));
            let mut x = open(&to);
            let got = [
                value(&mut x, &format!("SUM(A[{name}])")),
                value(&mut x, "SUM(B[qty])"),
                value(&mut x, "SUM(A[Times])"),
                value(&mut x, "SUM(Total[sum])"),
            ];
            let should = [a.version, b.version, a.version * factor, a.version];
            assert_eq!(got.to_vec(), should.map(Value::from), "{at}\n{out}");
            let kept = files.kept.is_some_and(|k| k[0] == Some(a) || k[1] == Some(b));
            from_cache += usize::from(!kept);
            saved += 1;
        }
    }
    // each way was taken
    assert!(
        saved > 20 && from_cache > 3 && refused > 3,
        "{saved} {from_cache} {refused}"
    );
}

/// The rows are said to be as old as they are, in the answer and in the file; an explicit `cache_abf` is
/// the data asked for, whatever its age.
#[test]
fn the_age_of_the_rows_goes_with_them() {
    let db = Database::start();
    let dir = TempDir::new("engine-kept-rows-age");
    let project = db.project(&dir);
    desktop_refreshes(&db, &project);
    let cache = dir.join("old.abf");
    std::fs::copy(cache_file(&project), &cache).unwrap();
    db.version.store(7, Ordering::SeqCst);
    let older =
        run(&mut open(&project), "table.get", json!({"name": "A"}))["refresh"]["last_refresh"].clone();
    let read = db.refresh(&mut open(&project), None)["refreshed_at"].clone();
    at(&cache_file(&project), 0);
    // what the project tells of the rows it shows
    let mut s = open(&project);
    let told = run(&mut s, "table.get", json!({"name": "A"}));
    assert_eq!(
        told["refresh"]["last_refresh"], read,
        "not {older}, the cache's: {told}"
    );
    assert_eq!(told["partitions"][0]["refresh"]["refreshed_time"], read, "{told}");
    let model = run(&mut s, "model.get", json!({"detail": "full"}));
    assert_eq!(model["refresh"]["last_refresh"], read);
    // the clock of the refresh is whole seconds: the save is made in another one
    std::thread::sleep(Duration::from_millis(1100));

    let to = dir.join("Shop.pbix");
    let out = run(&mut open(&project), "file.save_as", json!({"path": to}));
    assert_eq!(
        (&out["read_at"]["A"], &out["read_at"]["B"]),
        (&read, &read),
        "{out}"
    );
    let said = out["warnings"].to_string();
    assert!(
        said.contains("A, B") && said.contains(read.as_str().unwrap()),
        "{said}"
    );
    let mut x = open(&to);
    assert_eq!(value(&mut x, "SUM(A[qty])"), 7);
    let table = run(&mut x, "table.get", json!({"name": "A"}));
    assert_eq!(table["refresh"]["last_refresh"], read);

    let mut s = open(&project);
    run(&mut s, "file.set_cache_abf", json!({"cache_abf": cache}));
    let to = dir.join("Old.pbix");
    run(&mut s, "file.save_as", json!({"path": to}));
    assert_eq!(value(&mut open(&to), "SUM(A[qty])"), 1);
}

/// A calculated table that cannot be computed over the new rows keeps its old values and is named; the
/// others follow.
#[test]
fn a_table_left_with_old_values_is_named() {
    let db = Database::start();
    let dir = TempDir::new("engine-kept-rows-stale");
    let project = db.project(&dir);
    let mut s = open(&project);
    let guard = "ROW(\"g\", IF(SUM(A[qty]) > 5, ERROR(\"too many\"), SUM(A[qty])))";
    db.calculated(&mut s, "Guard", guard);
    desktop_refreshes(&db, &project);
    at(&cache_file(&project), 0);
    db.version.store(9, Ordering::SeqCst);
    let mut s = open(&project);
    db.refresh(&mut s, None);
    let to = dir.join("Shop.pbix");
    let out = run(&mut s, "file.save_as", json!({"path": to}));
    let named = |w: &Value| w.as_str().unwrap().contains("cannot compute what Guard hold");
    assert!(out["warnings"].as_array().unwrap().iter().any(named), "{out}");
    let mut x = open(&to);
    assert_eq!(value(&mut x, "SUM(Total[sum])"), 9);
    assert_eq!(value(&mut x, "SUM(Guard[g])"), 1);
}

/// Every stored column of a PBIX, by table and column.
fn stored(pbix: &Path) -> std::collections::BTreeMap<String, String> {
    let package = bicraft_opc::Package::read_bytes(&std::fs::read(pbix).unwrap()).unwrap();
    let part = package.get(bicraft_pbix::DATA_MODEL).unwrap();
    let limits = bicraft_pbix::DataModelLimits::default();
    let editor = bicraft_pbix::structural::DataModelEditor::open(&part.data, &limits).unwrap();
    let mut out = std::collections::BTreeMap::new();
    for t in &editor.base().tables {
        for c in t.columns.iter().filter(|c| !c.is_row_number()) {
            let values = editor.column_values(&t.name, &c.name).unwrap();
            out.insert(format!("{}[{}]", t.name, c.name), format!("{values:?}"));
        }
    }
    out
}

/// A project refreshed since Desktop's cache, then edited in any order: the PBIX saved holds what a
/// refresh of all of it gives, without asking the database.
#[test]
fn rows_refreshed_then_edited_are_those_of_a_full_refresh() {
    for seed in 1..=6u64 {
        let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let db = Database::start();
        let dir = TempDir::new("engine-kept-rows-edited");
        let project = db.project(&dir);
        let mut s = open(&project);
        let seen = json!({"table": "B", "name": "Seen", "data_type": "int64", "expression": "B[qty] + SUM(A[Times])"});
        run(&mut s, "column.add", seen);
        run(&mut s, "file.save", json!({}));
        desktop_refreshes(&db, &project);
        at(&cache_file(&project), 0);
        db.version.store(5, Ordering::SeqCst);
        let mut s = open(&project);
        db.refresh(&mut s, None);
        let mut names = ["qty".to_string(), "qty".to_string()];
        let mut said = Vec::new();
        // each kind once, in an order of its own, and some again
        let mut kinds: Vec<u64> = (0..5).collect();
        for i in (1..kinds.len()).rev() {
            kinds.swap(i, dice.roll(i as u64 + 1) as usize);
        }
        kinds.extend([dice.roll(5), dice.roll(5)]);
        for (step, kind) in kinds.into_iter().enumerate() {
            let t = usize::from(kind == 1);
            let (id, p) = match kind {
                0 | 1 => {
                    let old = std::mem::replace(&mut names[t], format!("qty{step}"));
                    let table = ["A", "B"][t];
                    let p = json!({"table": table, "name": old, "new_name": names[t]});
                    ("column.rename", p)
                }
                2 => {
                    let e = format!("A[{}] * {}", names[0], step + 3);
                    (
                        "column.set",
                        json!({"table": "A", "name": "Times", "expression": e}),
                    )
                }
                3 => {
                    let e = format!("ADDCOLUMNS(A, \"s\", SUM(B[Seen]) + {step})");
                    let source = json!({"source_type": "calculated", "expression": e});
                    (
                        "table.add",
                        json!({"name": format!("New{step}"), "partition": source}),
                    )
                }
                _ => {
                    let e = format!("A[Times] + SUM(B[{}])", names[1]);
                    let p = json!({"table": "A", "name": format!("More{step}"), "data_type": "int64", "expression": e});
                    ("column.add", p)
                }
            };
            said.push(format!("{id} {p}"));
            run(&mut s, id, p);
        }
        run(&mut s, "file.save", json!({}));
        let to = dir.join("out.pbix");
        let asked = db.srv.seen().logins.len();
        let out = open(&project).execute("file.save_as", &json!({"path": to}));
        let out = out.unwrap_or_else(|e| panic!("seed {seed}: {said:#?}\n{e}"));
        assert_eq!(db.srv.seen().logins.len(), asked, "seed {seed}");
        let saved = stored(&to);
        assert!(
            saved[&format!("A[{}]", names[0])].contains('5'),
            "seed {seed}: {saved:#?}"
        );
        db.refresh(&mut open(&to), None);
        assert_eq!(saved, stored(&to), "seed {seed}: {said:#?}\n{out}");
    }
}

/// A calculated column that cannot be computed over the newer rows keeps its values under the expression
/// a rename gave it, and is named; what reads it follows.
#[test]
fn a_column_left_with_old_values_follows_the_rename() {
    let db = Database::start();
    let dir = TempDir::new("engine-kept-rows-left");
    let project = db.project(&dir);
    let mut s = open(&project);
    // (a table of its own, whose rows no refresh replaces)
    run(
        &mut s,
        "table.import",
        json!({"name": "Alone", "dax": "ROW(\"k\", 1)"}),
    );
    let guard = "IF(SUM(A[qty]) > 5, ERROR(\"too many\"), SUM(A[qty]))";
    run(
        &mut s,
        "column.add",
        json!({"table": "Alone", "name": "Guard", "data_type": "int64", "expression": guard}),
    );
    run(&mut s, "file.save", json!({}));
    desktop_refreshes(&db, &project);
    at(&cache_file(&project), 0);
    db.version.store(9, Ordering::SeqCst);
    let mut s = open(&project);
    db.refresh(&mut s, None);
    let rename = json!({"table": "A", "name": "qty", "new_name": "Quantity"});
    run(&mut s, "column.rename", rename);
    run(&mut s, "file.save", json!({}));
    let to = dir.join("Shop.pbix");
    let out = run(&mut open(&project), "file.save_as", json!({"path": to}));
    let named = |w: &Value| {
        w.as_str()
            .unwrap()
            .contains("cannot compute what 'Alone'[Guard] hold")
    };
    assert!(out["warnings"].as_array().unwrap().iter().any(named), "{out}");
    let mut x = open(&to);
    assert_eq!(value(&mut x, "SUM(A[Quantity])"), 9);
    assert_eq!(value(&mut x, "SUM(Total[sum])"), 9);
    assert_eq!(value(&mut x, "SUM(Alone[Guard])"), 1);
}

/// A column read from another column of its source since Desktop's cache takes the rows a refresh kept
/// for it, though the cache is the newer file; the other tables keep the cache's.
#[test]
fn a_column_of_another_source_column_takes_the_rows_kept() {
    let db = Database::start();
    let dir = TempDir::new("engine-kept-rows-source");
    let project = db.project(&dir);
    db.version.store(5, Ordering::SeqCst);
    desktop_refreshes(&db, &project);
    let mut s = open(&project);
    let b = s.model.as_mut().unwrap().table_mut("B").unwrap();
    let c = b.columns.iter_mut().find(|c| c.name == "qty").unwrap();
    c.source_column = Some("id".into());
    s.dirty = true;
    s.revision += 1;
    run(&mut s, "file.save", json!({}));
    db.version.store(7, Ordering::SeqCst);
    db.refresh(&mut s, None);
    at(&kept_file(&project), 0);
    at(&cache_file(&project), 1);
    let to = dir.join("Shop.pbix");
    let asked = db.srv.seen().logins.len();
    run(&mut open(&project), "file.save_as", json!({"path": to}));
    assert_eq!(db.srv.seen().logins.len(), asked);
    let mut x = open(&to);
    assert_eq!(value(&mut x, "SUM(B[qty])"), 1);
    assert_eq!(value(&mut x, "SUM(A[qty])"), 5);
}

fn stored_partitions(pbix: &Path, table: &str) -> Vec<(String, u64)> {
    let package = bicraft_opc::Package::read_bytes(&std::fs::read(pbix).unwrap()).unwrap();
    let part = package.get(bicraft_pbix::DATA_MODEL).unwrap();
    let limits = bicraft_pbix::DataModelLimits::default();
    let editor = bicraft_pbix::structural::DataModelEditor::open(&part.data, &limits).unwrap();
    editor.stored_partitions(table).unwrap()
}

/// The rows of a table of two queries go to the partition each came from, those of a refresh policy to
/// its ranges.
#[test]
fn each_partition_has_its_rows() {
    let db = Database::start();
    let dir = TempDir::new("engine-kept-rows-parts");
    let project = db.project(&dir);
    let mut s = open(&project);
    let model = s.model.as_mut().unwrap();
    let b = model.tables.iter_mut().find(|t| t.name == "B").unwrap();
    let mut second = b.partitions[0].clone();
    second.name = "Second".into();
    second.expression = Some(format!(
        "let Two = {} in Table.Combine({{Table.Buffer(Two), Table.Buffer(Two)}})",
        db.query("b", 60)
    ));
    b.partitions.push(second);
    s.dirty = true;
    s.revision += 1;
    run(&mut s, "file.save", json!({}));
    db.refresh(&mut s, None);
    // the rows of B are not read again
    db.refresh(&mut s, Some("A"));
    let to = dir.join("Shop.pbix");
    run(&mut open(&project), "file.save_as", json!({"path": to}));
    let rows: Vec<u64> = stored_partitions(&to, "B").iter().map(|(_, n)| *n).collect();
    assert_eq!(rows, [1, 2]);

    let csv = dir.join("sales.csv");
    std::fs::write(
        &csv,
        "Day,Qty\n2026-01-01,1\n2026-01-02,2\n2026-01-02,3\n2026-01-03,4\n",
    )
    .unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    for (name, day) in [("RangeStart", 1), ("RangeEnd", 2)] {
        run(
            &mut s,
            "expression.add",
            json!({"name": name, "expression": format!(
                "#datetime(2026, 1, {day}, 0, 0, 0) meta [IsParameterQuery=true, Type=\"DateTime\", IsParameterQueryRequired=true]")}),
        );
    }
    let m = format!(
        "let Source = Csv.Document(File.Contents(\"{}\")), H = Table.PromoteHeaders(Source), \
         T = Table.TransformColumnTypes(H, {{{{\"Day\", type datetime}}, {{\"Qty\", Int64.Type}}}}), \
         F = Table.SelectRows(T, each [Day] >= RangeStart and [Day] < RangeEnd) in F",
        csv.display()
    );
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": m}}),
    );
    for (name, t) in [("Day", "dateTime"), ("Qty", "int64")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": t, "source_column": name}),
        );
    }
    run(
        &mut s,
        "table.set_refresh_policy",
        json!({"table": "Sales", "store": {"n": 1, "unit": "month"}, "refresh": {"n": 3, "unit": "day"}}),
    );
    let project = dir.join("ranges/Shop.pbip");
    run(&mut s, "file.save_as", json!({"path": project}));
    run(
        &mut s,
        "model.refresh",
        json!({"data_root": dir.path(), "effective_date": "2026-01-03", "apply_refresh_policy": true}),
    );
    // the file is not there any more: the rows are those kept
    std::fs::remove_file(&csv).unwrap();
    let to = dir.join("Ranges.pbix");
    run(&mut open(&project), "file.save_as", json!({"path": to}));
    let parts = stored_partitions(&to, "Sales");
    let days: Vec<(&str, u64)> = parts
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| (name.as_str(), *n))
        .collect();
    assert_eq!(
        days,
        [("2026Q10101", 1), ("2026Q10102", 2), ("2026Q10103", 1)],
        "{parts:?}"
    );
}

/// A redacted copy of a project whose last refresh is newer than Desktop's `cache.abf` has the rows
/// of that refresh, and its columns computed from them.
#[test]
fn a_redacted_copy_has_the_rows_of_the_last_refresh() {
    let dir = TempDir::new("engine-kept-rows-redacted");
    let db = Database::start();
    let project = db.project(&dir);
    desktop_refreshes(&db, &project);
    at(&cache_file(&project), 1);
    db.version.store(7, Ordering::SeqCst);
    db.refresh(&mut open(&project), None);
    at(&kept_file(&project), 2);
    let copy = dir.join("shared/Copy.pbip");
    run(
        &mut Session::new(),
        "file.redact",
        json!({"path": project, "out": copy}),
    );
    let mut s = open(&copy);
    assert_eq!(value(&mut s, "SUM(A[qty])"), json!(7));
    assert_eq!(value(&mut s, "SUM(A[Times])"), json!(14));
}

/// A parameter changed: the rows `cache.abf` has are older than the model, which the answers, the state and
/// the PBIX saved say until a refresh; those of a table that does not read it are not.
#[test]
fn older_rows_are_said_until_the_refresh() {
    let db = Database::start();
    let dir = TempDir::new("engine-kept-rows-older");
    let project = db.project(&dir);
    let mut s = open(&project);
    let limit = "60 meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=true]";
    run(
        &mut s,
        "expression.add",
        json!({"name": "Limit", "expression": limit}),
    );
    let model = s.model.as_mut().unwrap();
    let own = model.tables.iter_mut().find(|x| x.name == "A").unwrap();
    let m = own.partitions[0].expression.clone().unwrap();
    own.partitions[0].expression = Some(m.replace("0, 0, 0, 60", "0, 0, 0, Limit"));
    s.dirty = true;
    s.revision += 1;
    run(&mut s, "file.save", json!({}));
    desktop_refreshes(&db, &project);
    let mut s = open(&project);
    let one = |s: &mut Session| told(s, "SUM(A[qty])").unwrap();
    let state = |s: &mut Session| run(s, "model.data_state", json!({}))["stale"].clone();
    assert_eq!(one(&mut s), (json!(1), "null".into()));
    assert_eq!(state(&mut s), json!([]));

    db.version.store(4, Ordering::SeqCst);
    run(&mut s, "parameter.set", json!({"values": {"Limit": 50}}));
    for again in ["changed", "saved", "opened again"] {
        assert_eq!(one(&mut s), (json!(1), "[\"A\"]".into()), "{again}");
        assert_eq!(value(&mut s, "SUM(Summed[s])"), json!(1), "{again}");
        assert_eq!(
            told(&mut s, "SUM(B[qty])").unwrap(),
            (json!(1), "null".into()),
            "{again}"
        );
        let rows = run(&mut s, "table.rows", json!({"table": "A"}));
        assert_eq!(rows["older_rows"], json!(["A"]), "{again}");
        assert_eq!(state(&mut s), json!(["A"]), "{again}");
        run(&mut s, "file.save", json!({}));
        if again == "saved" {
            s = open(&project);
        }
    }
    let out = run(
        &mut open(&project),
        "file.save_as",
        json!({"path": dir.join("Older.pbix")}),
    );
    assert!(
        out["warnings"].to_string().contains("written for A are older"),
        "{out}"
    );

    db.refresh(&mut s, None);
    assert_eq!(one(&mut s), (json!(4), "null".into()));
    assert_eq!(state(&mut s), json!([]));
    assert_eq!(one(&mut open(&project)), (json!(4), "null".into()));
}

/// The rows a project takes along are made before it is saved as another one, where a cancellation still stops the
/// save: they are those of the model as it is saved, with the data source version that a save adds. Made of another
/// model, they would be made again once the save is done and nothing stops it.
#[test]
fn the_rows_made_before_a_save_as_are_those_it_takes_along() {
    for format in ["pbip-tmdl", "pbip-tmsl"] {
        let dir = TempDir::new("engine-kept-rows-ready");
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        run(
            &mut s,
            "table.import",
            json!({"name": "A", "m": "#table(type table [N = Int64.Type], {{1}, {2}})"}),
        );
        run(&mut s, "file.save_as", json!({"path": dir.join("Shop.pbip")}));
        run(&mut s, "model.refresh", json!({}));
        // (as in a project of an earlier version, or of another program)
        let model = s.model.as_mut().unwrap();
        assert!(
            model
                .extra
                .shift_remove("defaultPowerBIDataSourceVersion")
                .is_some()
        );
        let rows = crate::kept_data::to_carry(&s).unwrap();
        let ready = crate::kept_data::make_ready(&s, &rows, format == "pbip-tmdl");
        let ready = ready.unwrap().unwrap();
        let to = dir.join("other").join("Shop.pbip");
        run(&mut s, "file.save_as", json!({"path": to, "format": format}));
        assert!(ready.is_of(s.model.as_ref().unwrap()), "{format}");
        assert_eq!(value(&mut open(&to), "SUM(A[N])"), json!(3), "{format}");
    }
}

/// A calculated table made over the rows a project keeps of a database is of those rows, whether they are of the last
/// refresh alone or newer than Desktop's (G978).
#[test]
fn a_calculated_table_is_made_over_the_rows_kept() {
    let db = Database::start();
    let dir = TempDir::new("engine-kept-rows-made");
    let project = db.project(&dir);
    for desktop in [false, true] {
        if desktop {
            desktop_refreshes(&db, &project);
            at(&cache_file(&project), 1);
        }
        db.version.store(7, Ordering::SeqCst);
        db.refresh(&mut open(&project), None);
        at(&kept_file(&project), 2);
        let mut s = open(&project);
        // (the database is not asked: its rows are others now)
        db.version.store(9, Ordering::SeqCst);
        let dax = "ROW(\"s\", SUM(A[qty]))";
        let made = run(&mut s, "table.import", json!({"name": "Made", "dax": dax}));
        assert_eq!(made["rows"], 1, "{made}");
        assert_eq!(value(&mut s, "SUM(Made[s])"), json!(7), "{desktop}");
    }
}
