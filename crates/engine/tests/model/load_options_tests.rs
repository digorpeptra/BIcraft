//! File › Options › Data load applied by `model.refresh` on a project or a PBIX (G106):
//! relationships from the data sources (a fake PostgreSQL server's foreign key) on first load and
//! followed on later refreshes, each only with its option on, and the parallel loading of tables.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{PgSettings, Session};
use bicraft_postgres::fake::{self, FakeServer, Reply, Script};
use bicraft_postgres::types::oid;
use bicraft_postgres::{sql, tls};

const USER: &str = "loader";
const PASSWORD: &str = "load-s3cret";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// public.orders (id, customer_id, qty) and public.customers (id, name); `keys` says whether the
/// catalog holds the key orders.customer_id → customers.id.
fn answer(keys: &AtomicBool, q: &str) -> Reply {
    if q == sql::OBJECTS {
        return Reply::rows(
            &[
                ("nspname", oid::NAME),
                ("relname", oid::NAME),
                ("relkind", oid::TEXT),
            ],
            &[
                &[Some("public"), Some("customers"), Some("r")],
                &[Some("public"), Some("orders"), Some("r")],
            ],
        );
    }
    if q == sql::FOREIGN_KEYS {
        let row: &[Option<&str>] = &[
            Some("orders_customer"),
            Some("public"),
            Some("orders"),
            Some("customer_id"),
            Some("public"),
            Some("customers"),
            Some("id"),
        ];
        let rows: Vec<&[Option<&str>]> = if keys.load(Ordering::SeqCst) {
            vec![row]
        } else {
            Vec::new()
        };
        let name = |n: &'static str| (n, oid::NAME);
        return Reply::rows(
            &[
                name("conname"),
                name("nspname"),
                name("relname"),
                name("attname"),
                name("nspname"),
                name("relname"),
                name("attname"),
            ],
            &rows,
        );
    }
    let table: (&[(&str, u32)], &[&[&str]]) = if q.contains("FROM \"public\".\"orders\"") {
        (
            &[("id", oid::INT4), ("customer_id", oid::INT4), ("qty", oid::INT4)],
            &[&["1", "10", "3"], &["2", "11", "5"], &["3", "10", "1"]],
        )
    } else if q.contains("FROM \"public\".\"customers\"") {
        (
            &[("id", oid::INT4), ("name", oid::TEXT)],
            &[&["10", "Ann"], &["11", "Bo"]],
        )
    } else {
        return Reply::Error("42P01".into(), format!("the fake does not know `{q}`"));
    };
    // the columns the statement names, else every column
    let items = q
        .strip_prefix("SELECT ")
        .and_then(|r| r.split_once(" FROM "))
        .map_or("*", |(i, _)| i);
    let picked: Vec<usize> = if items == "*" {
        (0..table.0.len()).collect()
    } else {
        items
            .split(", ")
            .filter_map(|c| table.0.iter().position(|(n, _)| *n == c.trim_matches('"')))
            .collect()
    };
    let cols: Vec<(&str, u32)> = picked.iter().map(|&i| table.0[i]).collect();
    let rows: Vec<Vec<Option<&str>>> = if q.ends_with(" LIMIT 0") {
        Vec::new()
    } else {
        table
            .1
            .iter()
            .map(|r| picked.iter().map(|&i| Some(r[i])).collect())
            .collect()
    };
    let refs: Vec<&[Option<&str>]> = rows.iter().map(Vec::as_slice).collect();
    Reply::rows(&cols, &refs)
}

fn server(keys: Arc<AtomicBool>) -> FakeServer {
    fake::start(Script::new(
        USER,
        PASSWORD,
        Arc::new(move |q: &str| answer(&keys, q)),
    ))
    .unwrap()
}

/// A model column: its name, the source column it loads and its type.
type Col = (&'static str, &'static str, &'static str);

/// `s` trusts the fake server and holds its credentials.
fn connect(s: &mut Session, srv: &FakeServer) {
    s.pg_settings = Some(PgSettings {
        extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
        ..PgSettings::default()
    });
    run(
        s,
        "source.credentials",
        json!({"kind": "postgresql", "server": srv.server(), "user": USER, "password": PASSWORD}),
    );
}

/// Orders and Customers loaded from the fake server, saved as a TMDL project in `dir`; the model
/// columns are named apart from the source columns they load.
fn shop(srv: &FakeServer, dir: &TempDir) -> Session {
    let mut s = shop_model(srv);
    let path = dir.path().join("Shop.pbip");
    run(
        &mut s,
        "file.save_as",
        json!({"path": path.to_string_lossy(), "format": "pbip-tmdl"}),
    );
    s
}

/// The model of [`shop`], not saved.
fn shop_model(srv: &FakeServer) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    connect(&mut s, srv);
    let tables: [(&str, &str, &[Col]); 2] = [
        (
            "Orders",
            "orders",
            &[
                ("OrderKey", "id", "int64"),
                ("CustomerKey", "customer_id", "int64"),
                ("Quantity", "qty", "int64"),
            ],
        ),
        (
            "Customers",
            "customers",
            &[("CustomerKey", "id", "int64"), ("Name", "name", "string")],
        ),
    ];
    for (name, item, columns) in tables {
        let m = format!(
            "let\n    Source = PostgreSQL.Database(\"{}\", \"shop\"),\n    \
             T = Source{{[Schema=\"public\",Item=\"{item}\"]}}[Data]\nin\n    T",
            srv.server()
        );
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": m}}),
        );
        for (c, source, ty) in columns {
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c, "data_type": ty, "source_column": source}),
            );
        }
    }
    s
}

/// The model of [`shop`] saved as a PBIX in `dir`, its tables written without rows (BIcraft
/// does not run the server's queries at a save), its `Settings` part's import option `import`
/// (`None`: no key, Desktop's off; BIcraft's new PBIX has it on), open in a session of its own.
fn shop_pbix(srv: &FakeServer, dir: &TempDir, import: Option<bool>) -> Session {
    let mut s = shop_model(srv);
    let path = dir.path().join("Shop.pbix");
    run(
        &mut s,
        "file.save_as",
        json!({"path": path.to_string_lossy(), "empty_tables": true}),
    );
    set_import_key(&path, import);
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path.to_string_lossy()}));
    connect(&mut s, srv);
    s
}

fn refresh(s: &mut Session) -> Value {
    run(s, "model.refresh", json!({"allow_connectors": ["postgresql"]}))
}

/// The session's "import relationships on first load" option (null: not set).
fn import_option(s: &Session) -> Value {
    s.snapshot()["model"]["relationship_import"].clone()
}

/// Sets (or removes, `None`) `QueriesSettings.RelationshipImportEnabled` in the `Settings` part of
/// the PBIX at `path`, as Desktop writes the option, keeping the part's other settings.
fn set_import_key(path: &std::path::Path, on: Option<bool>) {
    let mut pkg = bicraft_opc::Package::open(path).unwrap();
    let part = pkg.get("Settings").unwrap();
    let (text, encoding) = bicraft_opc::decode_text(&part.name, &part.data).unwrap();
    let mut settings: Value = serde_json::from_str(&text).unwrap();
    let queries = settings["QueriesSettings"].as_object_mut().unwrap();
    match on {
        Some(v) => {
            queries.insert("RelationshipImportEnabled".into(), json!(v));
        }
        None => {
            queries.remove("RelationshipImportEnabled");
        }
    }
    pkg.put(
        "Settings",
        bicraft_opc::encode_text(&settings.to_string(), encoding),
        false,
    );
    std::fs::write(path, pkg.to_bytes().unwrap()).unwrap();
}

/// (from, to, active) of each relationship.
fn relationships(s: &Session) -> Vec<(String, String, bool)> {
    s.model
        .as_ref()
        .unwrap()
        .relationships
        .iter()
        .map(|r| {
            (
                format!("{}[{}]", r.from_table, r.from_column),
                format!("{}[{}]", r.to_table, r.to_column),
                r.is_active,
            )
        })
        .collect()
}

#[test]
fn first_load_imports_a_sources_foreign_key_only_with_the_option_on() {
    let keys = Arc::new(AtomicBool::new(true));
    let srv = server(keys);

    // off (not set): the key is not read, nothing is added
    let dir = TempDir::new("load-options-import-off");
    let mut s = shop(&srv, &dir);
    let r = refresh(&mut s);
    assert_eq!(r["new_tables"], json!(["Orders", "Customers"]), "{r}");
    assert!(r.get("source_relationships").is_none(), "{r}");
    assert!(relationships(&s).is_empty());

    // on: the key becomes a many-to-one relationship between the model's columns
    let dir = TempDir::new("load-options-import-on");
    let mut s = shop(&srv, &dir);
    run(&mut s, "model.set", json!({"relationship_import": true}));
    let r = refresh(&mut s);
    assert_eq!(
        r["source_relationships"]["added"],
        json!([{"from": "Orders[CustomerKey]", "to": "Customers[CustomerKey]"}]),
        "{r}"
    );
    assert_eq!(
        relationships(&s),
        [(
            "Orders[CustomerKey]".to_string(),
            "Customers[CustomerKey]".to_string(),
            true
        )]
    );
    // in the refresh's undo step
    run(&mut s, "edit.undo", json!({}));
    assert!(relationships(&s).is_empty());
}

#[test]
fn a_refresh_updates_or_deletes_imported_relationships_only_with_the_option_on() {
    let keys = Arc::new(AtomicBool::new(true));
    let srv = server(Arc::clone(&keys));
    let dir = TempDir::new("load-options-refresh");
    let mut s = shop(&srv, &dir);
    run(&mut s, "model.set", json!({"relationship_import": true}));
    refresh(&mut s);
    assert_eq!(relationships(&s).len(), 1);

    // the key vanishes from the source: with the option off the relationship stays
    keys.store(false, Ordering::SeqCst);
    let r = refresh(&mut s);
    assert!(r.get("source_relationships").is_none(), "{r}");
    assert_eq!(relationships(&s).len(), 1);

    // on: the relationship imported from the key goes with it
    run(&mut s, "model.set", json!({"relationship_refresh": true}));
    let r = refresh(&mut s);
    assert_eq!(
        r["source_relationships"]["removed"],
        json!([{"from": "Orders[CustomerKey]", "to": "Customers[CustomerKey]"}]),
        "{r}"
    );
    assert!(relationships(&s).is_empty());
}

/// A PBIX refresh applies the relationship options as a project's does: the key of the tables it
/// loads for the first time (those the file holds no rows for) imported only with the option on,
/// written into the file with the rows and recorded there, so a later refresh deletes it when the
/// key goes.
#[test]
fn a_pbix_refresh_imports_a_sources_foreign_key_only_with_the_option_on() {
    let keys = Arc::new(AtomicBool::new(true));
    let srv = server(Arc::clone(&keys));

    // off (not set): nothing is added
    let dir = TempDir::new("load-options-pbix-off");
    let mut s = shop_pbix(&srv, &dir, None);
    let r = refresh(&mut s);
    assert_eq!(r["format"], "pbix", "{r}");
    assert!(r.get("source_relationships").is_none(), "{r}");
    assert!(relationships(&s).is_empty());

    // on: the tables are new (the file held no rows), the key becomes a relationship; the
    // option is applied by the refresh right after it is set, and stays unsaved
    let dir = TempDir::new("load-options-pbix-on");
    let mut s = shop_pbix(&srv, &dir, None);
    run(&mut s, "model.set", json!({"relationship_import": true}));
    assert!(s.dirty, "a changed option is an unsaved edit");
    let r = refresh(&mut s);
    assert_eq!(r["new_tables"], json!(["Orders", "Customers"]), "{r}");
    assert_eq!(
        r["source_relationships"]["added"],
        json!([{"from": "Orders[CustomerKey]", "to": "Customers[CustomerKey]"}]),
        "{r}"
    );
    assert_eq!(
        relationships(&s),
        [(
            "Orders[CustomerKey]".to_string(),
            "Customers[CustomerKey]".to_string(),
            true
        )]
    );
    // the relationship is written into the file with the rows; the option is still unsaved
    assert!(s.dirty, "the option is not saved by the refresh");
    let path = dir.path().join("Shop.pbix");
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(relationships(&back), relationships(&s));
    assert_ne!(import_option(&back), json!(true));
    // a save writes it
    run(&mut s, "file.save", json!({}));
    assert!(!s.dirty);
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(import_option(&back), json!(true));
    assert_eq!(relationships(&back), relationships(&s));

    // the key vanishes: the relationship is followed only with the update option on
    keys.store(false, Ordering::SeqCst);
    let r = refresh(&mut s);
    assert_eq!(r["new_tables"], json!([]), "the tables hold rows now: {r}");
    assert!(r.get("source_relationships").is_none(), "{r}");
    run(&mut s, "model.set", json!({"relationship_refresh": true}));
    let r = refresh(&mut s);
    assert_eq!(
        r["source_relationships"]["removed"],
        json!([{"from": "Orders[CustomerKey]", "to": "Customers[CustomerKey]"}]),
        "{r}"
    );
    assert!(relationships(&s).is_empty());
}

/// The option comes from the PBIX's own `Settings` part: on there, the refresh imports the key
/// with no `model.set` and leaves nothing unsaved; absent there (Desktop's off), it does not.
#[test]
fn a_pbix_refresh_reads_the_import_option_from_its_settings_part() {
    let keys = Arc::new(AtomicBool::new(true));
    let srv = server(keys);
    for on in [Some(true), None] {
        let dir = TempDir::new("load-options-pbix-settings");
        let mut s = shop_pbix(&srv, &dir, on);
        let r = refresh(&mut s);
        if on == Some(true) {
            assert_eq!(
                r["source_relationships"]["added"],
                json!([{"from": "Orders[CustomerKey]", "to": "Customers[CustomerKey]"}]),
                "{r}"
            );
            assert_eq!(relationships(&s).len(), 1);
        } else {
            assert!(r.get("source_relationships").is_none(), "{r}");
            assert!(relationships(&s).is_empty());
        }
        assert!(!s.dirty, "nothing was changed in the session: {r}");
    }
}

/// Changed Data load options alone do not stop a PBIX refresh (it applies them, they stay
/// unsaved); a model edit beside them still does, as it would be refreshed away.
#[test]
fn a_pbix_refresh_runs_with_unsaved_options_but_not_with_unsaved_model_edits() {
    let keys = Arc::new(AtomicBool::new(true));
    let srv = server(keys);
    let dir = TempDir::new("load-options-pbix-unsaved");
    let mut s = shop_pbix(&srv, &dir, None);
    run(&mut s, "model.set", json!({"parallel_loading": 2}));
    run(&mut s, "model.set", json!({"relationship_import": true}));
    let r = refresh(&mut s);
    assert_eq!(r["parallel_loads"], 2, "the unsaved width is applied: {r}");
    assert!(s.dirty);
    assert_eq!(s.snapshot()["model"]["parallel_loading"], 2, "kept unsaved");
    // a second refresh still runs: the options are still the only unsaved edits
    refresh(&mut s);
    // a model edit after them: refused, the edit would be lost
    run(&mut s, "model.set", json!({"discourage_implicit_measures": true}));
    let e = s
        .execute("model.refresh", &json!({"allow_connectors": ["postgresql"]}))
        .unwrap_err();
    assert!(e.contains("unsaved edits"), "{e}");
    // and an option changed after a model edit does not make the edits options alone
    let dir = TempDir::new("load-options-pbix-unsaved-model");
    let mut s = shop_pbix(&srv, &dir, None);
    run(&mut s, "model.set", json!({"discourage_implicit_measures": true}));
    run(&mut s, "model.set", json!({"relationship_refresh": true}));
    let e = s
        .execute("model.refresh", &json!({"allow_connectors": ["postgresql"]}))
        .unwrap_err();
    assert!(e.contains("unsaved edits"), "{e}");
}

/// Tables T0…T5 of different rows, saved as a TMDL project.
fn many_tables(dir: &TempDir) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Many"}));
    for i in 0..6 {
        let rows: Vec<String> = (0..=i).map(|r| format!("{{{r}, \"t{i}r{r}\"}}")).collect();
        run(
            &mut s,
            "table.import",
            json!({"name": format!("T{i}"), "m": format!("#table(type table [K = number, V = text], {{{}}})", rows.join(", "))}),
        );
    }
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.path().join("Many.pbip").to_string_lossy(), "format": "pbip-tmdl"}),
    );
    s
}

fn all_rows(s: &mut Session) -> Vec<Value> {
    (0..6)
        .map(|i| run(s, "table.rows", json!({"table": format!("T{i}")}))["rows"].clone())
        .collect()
}

fn table_order(r: &Value) -> Vec<Value> {
    r["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["table"].clone())
        .collect()
}

#[test]
fn a_parallel_refresh_gives_the_serial_model_and_its_errors_in_order() {
    let dir = TempDir::new("load-options-parallel");
    let mut s = many_tables(&dir);
    let r = run(&mut s, "model.set", json!({"parallel_loading": 1}));
    assert_eq!(r["parallel_loading"], 1, "{r}");
    let serial = run(&mut s, "model.refresh", json!({"full": true}));
    assert_eq!(serial["parallel_loads"], 1, "{serial}");
    let serial_rows = all_rows(&mut s);

    run(&mut s, "model.set", json!({"parallel_loading": 4}));
    assert_eq!(s.snapshot()["model"]["parallel_loading"], 4);
    let parallel = run(&mut s, "model.refresh", json!({"full": true}));
    assert_eq!(parallel["parallel_loads"], 4, "{parallel}");
    assert_eq!(table_order(&parallel), table_order(&serial));
    assert_eq!(all_rows(&mut s), serial_rows);

    // the setting is saved with the model
    run(&mut s, "file.save", json!({}));
    let mut back = Session::new();
    run(
        &mut back,
        "file.open",
        json!({"path": dir.path().join("Many.pbip").to_string_lossy()}),
    );
    assert_eq!(back.snapshot()["model"]["parallel_loading"], 4);

    // failing tables: each says why, in the model's order
    for (t, why) in [("T4", "fourth broken"), ("T1", "first broken")] {
        run(
            &mut s,
            "partition.set",
            json!({"table": t, "expression": format!("error \"{why}\"")}),
        );
    }
    let e = s.execute("model.refresh", &json!({"full": true})).unwrap_err();
    let (first, fourth) = (e.find("table 'T1'"), e.find("table 'T4'"));
    assert!(first.is_some() && fourth.is_some() && first < fourth, "{e}");
    assert!(e.contains("first broken") && e.contains("fourth broken"), "{e}");
}
