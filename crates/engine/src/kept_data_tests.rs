//! The rows a project over a database keeps (kept_data.rs, gap G270), against the scripted fake
//! server of `bicraft-postgres`: the next session's rows and what it says of them, git, the
//! removal, a server's workspace.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use bicraft_postgres::fake::{self, FakeServer, Reply, Script};
use bicraft_postgres::types::oid;
use bicraft_postgres::{Settings, sql, tls};
use serde_json::{Value, json};

use super::{Git, IGNORE_LINE, git_state, keep_out_of_git};
use crate::refresh::SNAPSHOT_FILE;
use crate::tempdir::TempDir;
use crate::{ServerConfig, Session};

const USER: &str = "reader-of-orders";
const PASSWORD: &str = "s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(q: &str) -> Reply {
    if q == sql::OBJECTS {
        return Reply::rows(
            &[
                ("nspname", oid::NAME),
                ("relname", oid::NAME),
                ("relkind", oid::TEXT),
            ],
            &[&[Some("public"), Some("orders"), Some("r")]],
        );
    }
    if q.contains("\"public\".\"orders\"") {
        return Reply::rows(
            &[("id", oid::INT4), ("qty", oid::INT8)],
            &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]],
        );
    }
    Reply::Error("42P01".into(), format!("relation in `{q}` does not exist"))
}

/// A project whose table `Orders` is loaded from a database and refreshed once.
struct Fixture {
    dir: TempDir,
    srv: FakeServer,
    refreshed: Value,
}

impl Fixture {
    /// `prepare` changes the project's folder before its first refresh.
    fn new(prepare: impl FnOnce(&Path)) -> Self {
        let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
        let dir = TempDir::new("engine-kept-data");
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": "Shop"}));
        sign_in(&mut s, &srv, USER);
        let m = format!(
            "let Source = PostgreSQL.Database(\"{}\", \"shop\"), \
             Orders = Source{{[Schema=\"public\",Item=\"orders\"]}}[Data] in Orders",
            srv.server()
        );
        run(
            &mut s,
            "source.load",
            json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["postgresql"]}),
        );
        run(&mut s, "file.save_as", json!({"path": dir.join("Shop.pbip")}));
        prepare(dir.path());
        let refreshed = run(
            &mut s,
            "model.refresh",
            json!({"allow_connectors": ["postgresql"]}),
        );
        Self { dir, srv, refreshed }
    }

    fn data(&self) -> PathBuf {
        self.dir.join("Shop.SemanticModel/.pbi/bicraft-data.bin")
    }

    fn open(&self) -> Session {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": self.dir.join("Shop.pbip")}));
        s
    }

    /// The state of `Orders`, the project's.
    fn state(&self, s: &mut Session) -> (String, Value) {
        let v = run(s, "model.data_state", json!({}));
        (v["tables"][0]["state"].as_str().unwrap().to_string(), v)
    }
}

/// Signs `user` in to the fake server, whose test authority the session trusts.
fn sign_in(s: &mut Session, srv: &FakeServer, user: &str) {
    s.pg_settings = Some(Settings {
        extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
        ..Settings::default()
    });
    run(
        s,
        "source.credentials",
        json!({"kind": "postgresql", "server": srv.server(), "user": user, "password": PASSWORD}),
    );
}

const ROWS: &str = "EVALUATE Orders ORDER BY Orders[id]";

#[test]
fn the_next_session_has_the_rows_and_says_when_they_were_read() {
    let f = Fixture::new(|_| ());
    let logins = f.srv.seen().logins.len();
    // no credential, no connector allowed
    let mut s = f.open();
    let out = run(&mut s, "dax.evaluate", json!({"query": ROWS}));
    assert_eq!(
        out["results"][0]["rows"].as_array().map(Vec::len),
        Some(2),
        "{out}"
    );
    assert_eq!(f.srv.seen().logins.len(), logins, "the database is not asked");
    let (state, v) = f.state(&mut s);
    assert_eq!(state, "kept", "{v}");
    assert_eq!(v["read_at"], f.refreshed["refreshed_at"]);
    assert_eq!(v["tables"][0]["read_at"], f.refreshed["refreshed_at"]);
    assert_eq!(
        (&v["connectors"], &v["git"]),
        (&json!(["postgresql"]), &json!("ignored"))
    );
    assert_eq!(v["sources"][0]["kind"], "postgresql");
    assert_eq!(
        s.snapshot()["model"]["data_state"],
        v,
        "the window is told the same"
    );

    let kept = crate::refresh::open_snapshot(&s).unwrap().unwrap();
    let text = format!("{:?}", kept.snapshot);
    for private in [USER, PASSWORD, "PostgreSQL.Database"] {
        assert!(!text.contains(private), "{private} is in the file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(f.data()).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "only the user reads the rows");
    }
}

#[test]
fn a_changed_query_and_another_sign_in_make_the_rows_stale() {
    let f = Fixture::new(|_| ());
    let mut s = f.open();
    sign_in(&mut s, &f.srv, USER);
    assert_eq!(f.state(&mut s).0, "kept");
    sign_in(&mut s, &f.srv, "someone-else");
    let (state, v) = f.state(&mut s);
    assert_eq!(
        (state.as_str(), &v["stale"]),
        ("other_sign_in", &json!(["Orders"]))
    );

    // the role a connection takes is an option of the query
    let table = f.dir.join("Shop.SemanticModel/definition/tables/Orders.tmdl");
    let text = std::fs::read_to_string(&table).unwrap();
    let changed = text.replace("\"shop\")", "\"shop\", [CommandTimeout = #duration(0, 0, 5, 0)])");
    assert_ne!(text, changed);
    std::fs::write(&table, changed).unwrap();
    let mut s = f.open();
    let (state, v) = f.state(&mut s);
    assert_eq!(
        (state.as_str(), &v["stale"]),
        ("query_changed", &json!(["Orders"]))
    );
    let e = s.execute("dax.evaluate", &json!({"query": ROWS})).unwrap_err();
    let at = f.refreshed["refreshed_at"].as_str().unwrap();
    assert!(
        e.contains("changed since its rows were read") && e.contains(at),
        "{e}"
    );

    // asked to, it reads them again
    sign_in(&mut s, &f.srv, USER);
    run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["postgresql"]}),
    );
    assert_eq!(f.state(&mut s).0, "kept");
    run(&mut s, "dax.evaluate", json!({"query": ROWS}));
}

#[test]
fn the_rows_are_removed_by_a_command() {
    let f = Fixture::new(|_| ());
    let mut s = f.open();
    run(&mut s, "dax.evaluate", json!({"query": ROWS}));
    let out = run(&mut s, "model.forget_data", json!({}));
    assert_eq!(out["project"]["removed"], true, "{out}");
    assert!(!f.data().exists());
    assert!(s.execute("dax.evaluate", &json!({"query": ROWS})).is_err());
    let (state, v) = f.state(&mut s);
    assert_eq!((state.as_str(), &v["missing"]), ("not_kept", &json!(["Orders"])));
    assert_eq!(
        run(&mut s, "model.forget_data", json!({}))["project"]["removed"],
        false
    );
}

#[test]
fn the_cache_of_loaded_tables_is_emptied_of_its_own_files_only() {
    let dir = TempDir::new("engine-kept-cache");
    let name = "0a".repeat(32);
    std::fs::create_dir_all(dir.join("tables")).unwrap();
    for f in [
        format!("{name}.rows"),
        format!("{name}.tmp1-0"),
        "mine.rows".into(),
    ] {
        std::fs::write(dir.join("tables").join(&f), "0123456789").unwrap();
    }
    let mut s = Session::new();
    s.set_kept_folder(dir.path().to_path_buf());
    let out = run(&mut s, "model.forget_data", json!({"cache": true}));
    assert_eq!(
        (&out["cache"]["files"], &out["cache"]["bytes"]),
        (&json!(2), &json!(20))
    );
    assert!(dir.join("tables/mine.rows").exists());
    assert!(out.get("project").is_none(), "{out}");
}

#[test]
fn a_refresh_covers_the_rows_with_a_gitignore_before_it_writes_them() {
    let f = Fixture::new(|dir| {
        std::fs::create_dir(dir.join(".git")).unwrap();
        std::fs::write(dir.join(".gitignore"), "target/").unwrap();
    });
    let ignore = std::fs::read_to_string(f.dir.join(".gitignore")).unwrap();
    assert_eq!(ignore, format!("target/\n{IGNORE_LINE}\n"));
    assert!(
        f.refreshed["warnings"].to_string().contains(".gitignore"),
        "{}",
        f.refreshed
    );

    // a line nearer to the file takes it in: nothing is written
    run(&mut f.open(), "model.forget_data", json!({}));
    std::fs::write(f.dir.join("Shop.SemanticModel/.gitignore"), "!bicraft-data.bin\n").unwrap();
    let mut s = f.open();
    sign_in(&mut s, &f.srv, USER);
    let e = s
        .execute("model.refresh", &json!({"allow_connectors": ["postgresql"]}))
        .unwrap_err();
    assert!(
        e.contains("nothing was written") && e.contains(".gitignore"),
        "{e}"
    );
    assert!(!f.data().exists());
}

#[test]
fn git_is_asked_as_it_answers() {
    let dir = TempDir::new("engine-kept-git");
    let root = dir.join("repo");
    let file = root.join("bi/Shop.SemanticModel/.pbi/bicraft-data.bin");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    // above the repository: not git's
    std::fs::write(dir.join(".gitignore"), IGNORE_LINE).unwrap();
    assert_eq!(git_state(&file, None), Git::NotIgnored);
    for (text, want) in [
        ("*.bin\n", Git::Ignored),
        ("*.bin\n!bicraft-data.bin\n", Git::NotIgnored),
        ("!*.bin\r\n.pbi/\r\n", Git::Ignored),
        ("# *.bin\n", Git::NotIgnored),
    ] {
        std::fs::write(root.join(".gitignore"), text).unwrap();
        assert_eq!(git_state(&file, None), want, "{text:?}");
    }
    // the file is in the index: ignoring it is too late
    let path = "bi/Shop.SemanticModel/.pbi/bicraft-data.bin";
    let index = |p: &str| [&b"DIRC\0\0\0\x02\0\0\0\x01"[..], p.as_bytes(), b"\0"].concat();
    std::fs::write(root.join(".git/index"), index(&path.replace("Shop", "Other"))).unwrap();
    assert_eq!(git_state(&file, None), Git::NotIgnored);
    std::fs::write(root.join(".git/index"), index(path)).unwrap();
    assert_eq!(git_state(&file, None), Git::Tracked);
    let said = keep_out_of_git(&file, None).unwrap().unwrap();
    assert!(said.contains("git rm --cached"), "{said}");
    // a workspace's root: nothing is read above it
    assert_eq!(git_state(&file, Some(&root.join("bi"))), Git::NotIgnored);
}

#[test]
fn a_server_keeps_a_workspace_s_rows_and_no_user_s_cache() {
    let f = Fixture::new(|_| ());
    let mut s = Session::server(ServerConfig::new(f.dir.path()).unwrap());
    run(&mut s, "file.open", json!({"path": "Shop.pbip"}));
    run(&mut s, "dax.evaluate", json!({"query": ROWS}));
    assert_eq!(f.state(&mut s).0, "kept");
    // the network is the server's to allow, not a caller's
    assert!(
        s.execute("model.refresh", &json!({"allow_connectors": ["postgresql"]}))
            .is_err()
    );
    assert_eq!(f.state(&mut s).0, "kept", "a refused refresh keeps the rows");
    assert!(s.reader_check("model.data_state", &json!({})).is_ok());
    assert!(s.reader_check("model.forget_data", &json!({})).is_err());
    assert!(s.execute("model.forget_data", &json!({"cache": true})).is_err());
    run(&mut s, "model.forget_data", json!({}));
    assert!(!f.data().exists());
}

#[test]
fn a_project_saved_as_another_one_takes_its_rows_along() {
    let f = Fixture::new(|_| ());
    let logins = f.srv.seen().logins.len();
    let saved = |s: &mut Session, name: &str, by: &str| {
        let dir = f.dir.join(name);
        match by {
            "project.new" => run(s, by, json!({"dir": dir, "name": "Shop"})),
            _ => run(s, by, json!({"path": dir.join("Shop.pbip")})),
        };
        dir
    };
    for by in ["file.save_as", "project.new"] {
        let dir = saved(&mut f.open(), by, by);
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": dir.join("Shop.pbip")}));
        let out = run(&mut s, "dax.evaluate", json!({"query": ROWS}));
        assert_eq!(out["results"][0]["row_count"], 2, "{by}: {out}");
        let (state, v) = f.state(&mut s);
        assert_eq!(
            (state.as_str(), &v["git"]),
            ("kept", &json!("ignored")),
            "{by}: {v}"
        );
        assert_eq!(v["read_at"], f.refreshed["refreshed_at"], "{by}");
    }
    assert_eq!(f.srv.seen().logins.len(), logins, "the database is not asked");
    let rows = |dir: &Path| dir.join("Shop.SemanticModel/.pbi/bicraft-data.bin");
    // the rows of a table removed before are not handed on
    let mut s = f.open();
    run(
        &mut s,
        "table.enter_data",
        json!({"name": "Other", "columns": ["a"], "rows": [["x"]]}),
    );
    run(&mut s, "table.remove", json!({"name": "Orders"}));
    let dir = saved(&mut s, "removed", "file.save_as");
    assert!(!rows(&dir).exists());
    // nor any when a project without data is asked for
    let dir = f.dir.join("bare");
    run(
        &mut f.open(),
        "file.save_as",
        json!({"path": dir.join("Shop.pbip"), "cache": false}),
    );
    assert!(!rows(&dir).exists());
    // nor in the project a reader downloads
    let zip = crate::convert::convert_on(&f.open(), &json!({"format": "pbip-tmdl"})).unwrap();
    let zip = bicraft_opc::Package::read_bytes(&zip.bytes).unwrap();
    assert!(zip.parts.iter().any(|p| p.name.ends_with("Shop.pbip")));
    assert!(!zip.parts.iter().any(|p| p.name.contains(SNAPSHOT_FILE)));
}

/// A report whose rows came from a database is saved as a PBIX with those rows: the database is
/// not asked again. After its query changed, the refusal says what to do first.
#[test]
fn a_pbix_takes_the_rows_read_from_the_database() {
    let f = Fixture::new(|_| ());
    let logins = f.srv.seen().logins.len();
    let mut s = f.open();
    let to = f.dir.join("Shop.pbix");
    run(&mut s, "file.save_as", json!({"path": to}));
    assert_eq!(f.srv.seen().logins.len(), logins, "the database is not asked");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": to}));
    let out = run(&mut s, "dax.evaluate", json!({"query": ROWS}));
    assert_eq!(
        out["results"][0]["rows"],
        json!([{"Orders[id]": 1, "Orders[qty]": 3}, {"Orders[id]": 2, "Orders[qty]": 5}]),
        "{out}"
    );

    // Close & Apply runs a query over the database again when its connector is allowed
    let mut s = f.open();
    sign_in(&mut s, &f.srv, USER);
    let table = &s.model.as_ref().unwrap().tables[0];
    let m = table.partitions[0].expression.clone().unwrap();
    let m = m.replace("\"shop\")", "\"shop\", [CommandTimeout = #duration(0, 0, 5, 0)])");
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Orders", "expression": m}], "allow_connectors": ["postgresql"]}),
    );
    let e = s
        .execute("file.save_as", &json!({"path": f.dir.join("Later.pbix")}))
        .unwrap_err();
    assert!(e.starts_with("refresh the report first"), "{e}");
}

/// A column that is no longer a number is not summed.
#[test]
fn a_column_made_a_text_is_not_summarized() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "csv": "Zip,Amount\n12345,1\n23456,2\n"}),
    );
    run(
        &mut s,
        "column.set",
        json!({"table": "T", "name": "Zip", "summarize_by": "sum"}),
    );
    run(
        &mut s,
        "column.set",
        json!({"table": "T", "name": "Zip", "data_type": "string"}),
    );
    let c = &s.model.as_ref().unwrap().tables[0].columns[0];
    assert_eq!(c.summarize_by.as_deref(), Some("none"));
}

/// Codes keep the zeros they start with, whichever way the file is loaded; months and days written
/// on two digits stay numbers.
#[test]
fn codes_keep_their_zeros() {
    let dir = TempDir::new("engine-codes");
    let csv = dir.join("a.csv");
    std::fs::write(&csv, "Zip,Month,Qty\n05914,01,10\n71239,12,20\n").unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let nav = run(&mut s, "source.navigate", json!({"path": csv}));
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "A", "m": nav["items"][0]["m"]}], "data_root": nav["data_root"]}),
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "B", "csv": "Zip,Month,Qty\n05914,01,10\n71239,12,20\n"}),
    );
    for t in ["A", "B"] {
        let q = format!("EVALUATE {t} ORDER BY {t}[Qty]");
        let out = run(&mut s, "dax.evaluate", json!({"query": q}));
        let first = &out["results"][0]["rows"][0];
        assert_eq!(first[format!("{t}[Zip]")], "05914", "{t}: {out}");
        assert_eq!(first[format!("{t}[Month]")], 1, "{t}: {out}");
    }
}

/// An empty sheet is listed with why it does not load, and is not made a table that no file can hold.
#[test]
fn a_table_without_columns_is_not_loaded() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let e = s
        .execute(
            "source.load",
            &json!({"tables": [{"name": "A", "m": "#table({}, {})"}]}),
        )
        .unwrap_err()
        .to_string();
    assert!(e.contains("without columns"), "{e}");
    assert!(s.model.as_ref().unwrap().tables.is_empty());
}

/// A file of a ZIP archive, taken out by the query Get data writes, loads into the model, is saved in a
/// PBIX and refreshed from the archive as it is then.
#[test]
fn a_file_of_an_archive_is_loaded_saved_and_refreshed() {
    let dir = TempDir::new("engine-archive");
    let zip = dir.join("shop.zip");
    let write = |rows: &str| {
        let mut p = bicraft_opc::Package::default();
        p.put("readme.md", rows.as_bytes().to_vec(), false);
        p.put("in/sales.csv", format!("Day,Qty\n{rows}").into_bytes(), false);
        std::fs::write(&zip, p.to_bytes().unwrap()).unwrap();
    };
    write("2024-01-05,3\n");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let nav = run(&mut s, "source.navigate", json!({"path": zip}));
    let items = nav["items"].as_array().unwrap();
    let item = items.iter().find(|i| i["name"] == "sales").expect("the file");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": item["m"]}], "data_root": nav["data_root"]}),
    );
    let pbix = dir.join("shop.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix}));
    let mut s = Session::new();
    run(
        &mut s,
        "file.open",
        json!({"path": pbix, "data_root": dir.path()}),
    );
    let mut total = || {
        let q = json!({"query": "EVALUATE ROW(\"n\", SUM(Sales[Qty]))"});
        run(&mut s, "dax.evaluate", q)["results"][0]["rows"][0]["[n]"].clone()
    };
    assert_eq!(total(), 3);
    write("2024-01-05,3\n2024-01-06,4\n");
    run(&mut s, "model.refresh", json!({}));
    let q = json!({"query": "EVALUATE ROW(\"n\", SUM(Sales[Qty]))"});
    assert_eq!(run(&mut s, "dax.evaluate", q)["results"][0]["rows"][0]["[n]"], 7);
}

/// `project.new` names the blank report's page and gives the empty model its culture.
#[test]
fn a_new_project_takes_a_page_name_and_a_culture() {
    let dir = TempDir::new("engine-new-project");
    let mut s = Session::new();
    run(
        &mut s,
        "project.new",
        json!({"dir": dir.path(), "name": "Umsatz", "page": "Seite 1", "culture": "de-DE"}),
    );
    let shown = s.report.as_ref().expect("the session has the report it wrote");
    assert_eq!(shown.pages[0].display_name, "Seite 1");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": dir.join("Umsatz.pbip")}));
    assert_eq!(s.report.as_ref().unwrap().pages[0].display_name, "Seite 1");
    assert_eq!(s.model.as_ref().unwrap().culture.as_deref(), Some("de-DE"));
    let e = Session::new()
        .execute(
            "project.new",
            &json!({"dir": dir.path(), "name": "Other", "culture": "xx-YY"}),
        )
        .unwrap_err();
    assert!(e.contains("xx-YY"), "{e}");
}

/// A project over `orders.csv`, over a shared query that reads it, and over nothing outside, saved
/// without rows, as 0.14 did (#50).
fn over_files() -> TempDir {
    let dir = TempDir::new("engine-kept-files");
    let csv = dir.join("orders.csv");
    std::fs::write(&csv, "Product,Amount\nMug,20\nLamp,30\n").unwrap();
    let text = format!(
        "Table.PromoteHeaders(Csv.Document(File.Contents(\"{}\")))",
        csv.display()
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "expression.add",
        json!({"name": "Rows", "expression": text}),
    );
    for (name, m) in [
        ("Orders", text.as_str()),
        ("Again", "let Source = Rows in Source"),
        ("Typed", "#table({\"A\"}, {{1}})"),
    ] {
        let load = json!({"tables": [{"name": name, "m": m}], "data_root": dir.path()});
        run(&mut s, "source.load", load);
    }
    run(&mut s, "file.save_as", json!({"path": dir.join("Shop.pbip")}));
    dir
}

#[test]
fn tables_over_files_are_missing_until_a_folder_is_allowed() {
    let dir = over_files();
    let pbip = dir.join("Shop.pbip");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": pbip}));
    let v = run(&mut s, "model.data_state", json!({}));
    assert_eq!(v["missing"], json!(["Orders", "Again"]), "{v}");
    assert_eq!((&v["files"], &v["connectors"]), (&json!(true), &json!([])));

    // a folder allowed: their queries run by themselves, in a session just opened as in this one
    let allowed = json!({"path": pbip, "data_root": dir.path()});
    let mut other = Session::new();
    run(&mut other, "file.open", allowed);
    let v = run(&mut other, "model.data_state", json!({}));
    assert_eq!((&v["missing"], &v["files"]), (&json!([]), &json!(false)), "{v}");
    s.data_root = Some(dir.path().to_path_buf());
    let v = run(&mut s, "model.data_state", json!({}));
    assert_eq!(v["missing"], json!([]), "the folder counts at once: {v}");
}

#[test]
fn a_table_over_files_beside_kept_ones_is_missing() {
    let dir = over_files();
    let pbip = dir.join("Shop.pbip");
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": pbip}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "data_root": dir.path()}),
    );
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": pbip}));
    let v = run(&mut s, "model.data_state", json!({}));
    assert_eq!(v["from"], "bicraft-data");
    assert_eq!(
        (&v["missing"], &v["stale"]),
        (&json!(["Again"]), &json!([])),
        "{v}"
    );
}
