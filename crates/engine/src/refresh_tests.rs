//! `model.refresh` over a fake Databricks warehouse (`testsupport/fake_databricks.rs`): the
//! snapshot it writes, the DAX evaluator reading it, staleness, partial refreshes, refusals, and
//! the M error context a failing table's text carries (G124).

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::tempdir::TempDir;

#[path = "../../../testsupport/fake_databricks.rs"]
pub(crate) mod fake_databricks;
use fake_databricks::{FakeServer, FakeTable, Warehouse};

const HOST: &str = "dbc-perso.cloud.databricks.com";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn warehouse() -> Warehouse {
    let mut tables = std::collections::HashMap::new();
    tables.insert(
        "main.comptes.v_transactions".to_string(),
        FakeTable::new(
            &[
                ("id", "STRING", "string"),
                ("date", "DATE", "date"),
                ("montant", "DECIMAL", "decimal(12,2)"),
                ("categorie_id", "STRING", "string"),
            ],
            vec![
                vec![json!("t1"), json!("2026-09-01"), json!("-42.10"), json!("c1")],
                vec![json!("t2"), json!("2026-09-03"), json!("2500.00"), json!("c2")],
                vec![json!("t3"), json!("2026-10-02"), json!("-7.90"), json!("c1")],
            ],
        ),
    );
    tables.insert(
        "main.comptes.dim_categories".to_string(),
        FakeTable::new(
            &[("id", "STRING", "string"), ("nom", "STRING", "string")],
            vec![
                vec![json!("c1"), json!("Courses")],
                vec![json!("c2"), json!("Salaire")],
            ],
        ),
    );
    Warehouse {
        token: "engine-test-token-0000".into(),
        warehouse_id: "0123abcd".into(),
        tables,
        ..Warehouse::default()
    }
}

fn partition(table: &str, columns: &[&str], types: &str) -> String {
    let cols = columns
        .iter()
        .map(|c| format!("\"{c}\""))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "let\n    Source = DatabricksMultiCloud.Catalogs(DatabricksHost, DatabricksHttpPath, [Catalog = null, Database = null, QueryTags = null, EnableAutomaticProxyDiscovery = null, Implementation = \"2.0\", Protocol = null]),\n    \
         Catalogue = Source{{[Name = DatabricksCatalog, Kind = \"Database\"]}}[Data],\n    \
         Schema = Catalogue{{[Name = DatabricksSchema, Kind = \"Schema\"]}}[Data],\n    \
         TableSource = Table.SelectRows(Schema, each [Name] = \"{table}\"){{0}}[Data],\n    \
         Colonnes = Table.SelectColumns(TableSource, {{{cols}}}),\n    \
         Types = Table.TransformColumnTypes(Colonnes, {{{types}}}),\n    \
         Limite = if RowLimit = null then Types else Table.FirstN(Types, RowLimit)\nin\n    Limite"
    )
}

/// A typical refreshed-project shape: two Databricks tables, a refresh-time table, a calculated
/// table, a calculated column and measures, saved as a PBIP project in `dir`.
fn project(dir: &TempDir) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Perso", "culture": "fr-FR"}));
    for (name, value) in [
        ("DatabricksHost", format!("\"{HOST}\"")),
        ("DatabricksHttpPath", "\"/sql/1.0/warehouses/0123abcd\"".into()),
        ("DatabricksCatalog", "\"main\"".into()),
        ("DatabricksSchema", "\"comptes\"".into()),
    ] {
        run(
            &mut s,
            "expression.add",
            json!({"name": name, "expression": format!("{value} meta [IsParameterQuery=true, Type=\"Text\", IsParameterQueryRequired=true]")}),
        );
    }
    run(
        &mut s,
        "expression.add",
        json!({"name": "RowLimit", "expression": "null meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=false]"}),
    );
    run(
        &mut s,
        "table.add",
        json!({"name": "Transactions", "partition": {"source_type": "m", "expression": partition(
            "v_transactions",
            &["id", "date", "montant", "categorie_id"],
            "{\"id\", type text}, {\"date\", type date}, {\"montant\", Currency.Type}, {\"categorie_id\", type text}",
        )}}),
    );
    for (name, ty, src) in [
        ("id", "string", "id"),
        ("Date", "dateTime", "date"),
        ("montant", "decimal", "montant"),
        ("categorie_id", "string", "categorie_id"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Transactions", "name": name, "data_type": ty, "source_column": src}),
        );
    }
    run(
        &mut s,
        "column.add",
        json!({"table": "Transactions", "name": "Mois", "data_type": "int64", "expression": "MONTH(Transactions[Date])"}),
    );
    run(
        &mut s,
        "table.add",
        json!({"name": "Catégorie", "partition": {"source_type": "m", "expression": partition(
            "dim_categories", &["id", "nom"], "{\"id\", type text}, {\"nom\", type text}")}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Catégorie", "name": "id", "data_type": "string"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Catégorie", "name": "Catégorie", "data_type": "string", "source_column": "nom"}),
    );
    run(
        &mut s,
        "table.add",
        json!({"name": "_Actualisation", "partition": {"source_type": "m", "expression":
            "let N = DateTimeZone.RemoveZone(DateTimeZone.UtcNow()) in #table(type table [#\"Actualisé le\" = datetime], {{N}})"}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "_Actualisation", "name": "Actualisé le", "data_type": "dateTime"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Transactions", "name": "Dépenses", "expression": "-CALCULATE(SUM(Transactions[montant]), Transactions[montant] < 0)"}),
    );
    run(
        &mut s,
        "table.add",
        json!({"name": "Résumé", "partition": {"source_type": "calculated", "expression":
            "ROW(\"Lignes\", COUNTROWS(Transactions), \"Total\", SUM(Transactions[montant]))"}}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Résumé", "name": "Lignes", "data_type": "int64", "source_column": "[Lignes]"}),
    );
    run(
        &mut s,
        "column.add",
        json!({"table": "Résumé", "name": "Total", "data_type": "decimal", "source_column": "[Total]"}),
    );
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Perso"}));
    s
}

fn connect(s: &mut Session, server: &FakeServer, token: &'static str) {
    s.test_endpoint = Some(TestEndpoint {
        host: HOST.into(),
        base: server.base.clone(),
        settings: bicraft_databricks::Settings {
            poll_initial: Duration::from_millis(5),
            poll_max: Duration::from_millis(20),
            retry_delay: Duration::from_millis(1),
            ..bicraft_databricks::Settings::default()
        },
    });
    s.token_source = Some(TokenSource(Arc::new(move || {
        bicraft_databricks::Token::new(token).ok_or_else(|| "no token".to_string())
    })));
}

fn snapshot_file(s: &Session) -> std::path::PathBuf {
    match &s.source {
        Some(Source::Project { project, .. }) => snapshot_path(project).unwrap(),
        other => panic!("{other:?}"),
    }
}

fn eval(s: &mut Session, query: &str) -> Value {
    run(s, "dax.evaluate", json!({"query": query}))
}

#[test]
fn refresh_writes_a_snapshot_the_dax_evaluator_reads() {
    let dir = TempDir::new("engine-refresh-main");
    let server = FakeServer::start(Warehouse {
        pending_polls: 2,
        chunk_rows: 2,
        ..warehouse()
    });
    let mut s = project(&dir);
    connect(&mut s, &server, "engine-test-token-0000");
    let r = run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["databricks"]}),
    );
    let tables: Vec<(String, String, u64)> = r["tables"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["table"].as_str().unwrap().to_string(),
                t["origin"].as_str().unwrap().to_string(),
                t["rows"].as_u64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        tables,
        [
            ("Transactions".to_string(), "m".to_string(), 3),
            ("Catégorie".into(), "m".into(), 2),
            ("_Actualisation".into(), "m".into(), 1),
            ("Résumé".into(), "dax".into(), 1),
        ]
    );
    assert_eq!(r["not_computed"], json!([]), "{r}");
    // project.new wrote a .gitignore that ignores the snapshot
    assert_eq!(r["warnings"], json!([]), "{r}");
    assert_eq!(r["connectors"], json!(["databricks"]));
    let sql: Vec<&str> = r["tables"][0]["statements"]
        .as_array()
        .unwrap()
        .iter()
        .map(|st| st["sql"].as_str().unwrap())
        .collect();
    assert_eq!(sql.len(), 2, "{sql:?}");
    assert_eq!(
        sql[1],
        "SELECT `id`, `date`, `montant`, `categorie_id` FROM `main`.`comptes`.`v_transactions`"
    );
    let path = snapshot_file(&s);
    assert!(path.is_file());
    assert!(
        !path.with_file_name("cache.abf").exists(),
        "cache.abf is never written"
    );
    let text = r.to_string();
    assert!(!text.contains("engine-test-token-0000"));

    let q = eval(
        &mut s,
        "EVALUATE ROW(\"d\", [Dépenses], \"n\", COUNTROWS('Résumé'), \"t\", MAX('Résumé'[Total]), \"m\", MAX(Transactions[Mois]), \"c\", COUNTROWS('Catégorie'))",
    );
    assert_eq!(q["data_source"], "bicraft-data");
    let row = &q["results"][0]["rows"][0];
    assert_eq!(row["[d]"], json!(50.0), "{q}");
    assert_eq!(row["[n]"], json!(1));
    assert_eq!(row["[t]"], json!(2450.0));
    assert_eq!(row["[m]"], json!(10));
    assert_eq!(row["[c]"], json!(2));

    // Another session reads the snapshot without any network access.
    drop(server);
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": dir.join("Perso.pbip")}));
    let q = eval(
        &mut again,
        "EVALUATE ROW(\"d\", [Dépenses], \"a\", COUNTROWS('_Actualisation'))",
    );
    assert_eq!(q["data_source"], "bicraft-data");
    assert_eq!(q["results"][0]["rows"][0]["[d]"], json!(50.0));
    assert_eq!(q["results"][0]["rows"][0]["[a]"], json!(1));

    // A changed query makes its table stale: it is not read from the snapshot any more.
    let expr = partition("v_transactions", &["id", "date", "montant", "categorie_id"], "{\"id\", type text}, {\"date\", type date}, {\"montant\", Currency.Type}, {\"categorie_id\", type text}")
        .replace("Limite = if", "Limite2 = 1,\n    Limite = if");
    run(
        &mut again,
        "partition.set",
        json!({"table": "Transactions", "expression": expr}),
    );
    let e = again
        .execute(
            "dax.evaluate",
            &json!({"query": "EVALUATE ROW(\"d\", [Dépenses])"}),
        )
        .unwrap_err();
    assert!(
        e.contains("external source") || e.contains("not available"),
        "{e}"
    );
    let q = eval(&mut again, "EVALUATE ROW(\"c\", COUNTROWS('Catégorie'))");
    assert_eq!(q["results"][0]["rows"][0]["[c]"], json!(2));
}

#[test]
fn partial_refresh_keeps_the_other_tables() {
    let dir = TempDir::new("engine-refresh-partial");
    let server = FakeServer::start(warehouse());
    let mut s = project(&dir);
    connect(&mut s, &server, "engine-test-token-0000");
    run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["databricks"]}),
    );
    let before = server.statements().len();
    let r = run(
        &mut s,
        "model.refresh",
        // (in the workspace's answers: this fake makes no result files, and refuses them first)
        json!({"tables": ["Catégorie"], "allow_connectors": "databricks", "external_links": false}),
    );
    assert_eq!(r["tables"].as_array().unwrap().len(), 1);
    assert_eq!(r["kept"], json!(3), "{r}");
    // the schema listing and one SELECT
    assert_eq!(server.statements().len(), before + 2);
    let q = eval(
        &mut s,
        "EVALUATE ROW(\"d\", [Dépenses], \"c\", COUNTROWS('Catégorie'))",
    );
    assert_eq!(q["results"][0]["rows"][0]["[d]"], json!(50.0));
}

#[test]
fn refresh_refusals_write_nothing() {
    let dir = TempDir::new("engine-refresh-refused");
    let server = FakeServer::start(warehouse());
    let mut s = project(&dir);
    connect(&mut s, &server, "engine-test-token-0000");
    // Without the connector allowed: the external source is refused, with the hint.
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(
        e.contains("external source") && e.contains("allow_connectors"),
        "{e}"
    );
    assert!(server.requests().is_empty());
    // A rejected token: nothing written, the token never shown.
    connect(&mut s, &server, "a-wrong-token-9999");
    let e = s
        .execute("model.refresh", &json!({"allow_connectors": ["databricks"]}))
        .unwrap_err();
    assert!(e.contains("HTTP 401") && !e.contains("a-wrong-token-9999"), "{e}");
    assert!(!snapshot_file(&s).exists());
    // Unknown connector, unknown table, not a project.
    assert!(
        s.execute("model.refresh", &json!({"allow_connectors": ["teradata"]}))
            .unwrap_err()
            .contains("unknown connector")
    );
    assert!(
        s.execute("model.refresh", &json!({"tables": ["Nope"]}))
            .unwrap_err()
            .contains("no table named `Nope`")
    );
    let mut m = Session::new();
    run(&mut m, "model.new", json!({"name": "X"}));
    assert!(
        m.execute("model.refresh", &json!({}))
            .unwrap_err()
            .contains("PBIP")
    );
}

#[test]
fn a_newer_cache_abf_wins_over_the_snapshot() {
    let dir = TempDir::new("engine-refresh-abf");
    let server = FakeServer::start(warehouse());
    let mut s = project(&dir);
    connect(&mut s, &server, "engine-test-token-0000");
    run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["databricks"]}),
    );
    assert!(active_snapshot(&s).is_some());
    // Desktop refreshed afterwards (simulated with an empty file newer than the snapshot; it is
    // never read by this check).
    let abf = snapshot_file(&s).with_file_name("cache.abf");
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(&abf, b"").unwrap();
    let later = std::time::SystemTime::now() + Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&abf)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert!(active_snapshot(&s).is_none());
    std::fs::remove_file(&abf).unwrap();
    assert!(active_snapshot(&s).is_some());
    // An explicit cache_abf wins too.
    let other = TempDir::new("engine-refresh-abf-explicit");
    let explicit = other.join("cache.abf");
    std::fs::write(&explicit, b"").unwrap();
    s.cache_abf = Some(explicit);
    assert!(active_snapshot(&s).is_none());
}

#[test]
fn fingerprints_follow_the_definition() {
    let dir = TempDir::new("engine-refresh-fp");
    let s = project(&dir);
    let m = s.model.as_ref().unwrap();
    let t = m.tables.iter().find(|t| t.name == "Transactions").unwrap();
    let a = table_fingerprint(m, t);
    assert_eq!(a, table_fingerprint(m, t));
    let mut m2 = m.clone();
    if let Some(e) = m2.expressions.iter_mut().find(|e| e.name == "DatabricksSchema") {
        e.expression = "\"autre\" meta [IsParameterQuery=true]".into();
    }
    let t2 = m2.tables.iter().find(|t| t.name == "Transactions").unwrap();
    assert_ne!(a, table_fingerprint(&m2, t2), "a referenced parameter changes it");
    let c = m.tables.iter().find(|t| t.name == "Catégorie").unwrap();
    let mut m3 = m.clone();
    if let Some(e) = m3.expressions.iter_mut().find(|e| e.name == "RowLimit") {
        e.description = Some("doc".into());
    }
    assert_eq!(
        table_fingerprint(m, c),
        table_fingerprint(&m3, c),
        "descriptions do not"
    );
}

/// The editor's preview of a step after an added column, in a session with the privacy firewall
/// on (the default) and no level set: the row limit reaches the warehouse (G140).
#[test]
fn a_preview_sends_its_row_limit_with_the_privacy_firewall_on() {
    let server = FakeServer::start(warehouse());
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Apercu", "culture": "fr-FR"}));
    connect(&mut s, &server, "engine-test-token-0000");
    let m = format!(
        "let\n    Source = DatabricksMultiCloud.Catalogs(\"{HOST}\", \"/sql/1.0/warehouses/0123abcd\", [Catalog = null, Database = null, QueryTags = null, EnableAutomaticProxyDiscovery = null, Implementation = \"2.0\", Protocol = null]),\n    \
         Catalogue = Source{{[Name = \"main\", Kind = \"Database\"]}}[Data],\n    \
         Schema = Catalogue{{[Name = \"comptes\", Kind = \"Schema\"]}}[Data],\n    \
         T = Schema{{[Name = \"v_transactions\", Kind = \"Table\"]}}[Data],\n    \
         Added = Table.AddColumn(T, \"Un\", each 1, Int64.Type)\nin\n    Added"
    );
    let p = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "limit": 1, "allow_connectors": ["databricks"]}),
    );
    assert_eq!(p["row_count"], 1, "{p}");
    let statements = server.statements();
    let rows: Vec<&String> = statements
        .iter()
        .filter(|q| q.contains("v_transactions") && !q.contains("LIMIT 0"))
        .collect();
    assert!(!rows.is_empty(), "{statements:?}");
    assert!(rows.iter().all(|q| q.contains("LIMIT 2")), "{statements:?}");
}

/// A project with one import table whose M is `m`, its model declaring `columns` as text, no rows
/// loaded: `model.refresh` runs the query.
fn project_with_query(dir: &TempDir, columns: &[&str], m: &str) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": m}}),
    );
    for c in columns {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": c, "data_type": "string"}),
        );
    }
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Shop"}));
    s
}

/// A query that fails at a step (a column renamed upstream, then named in its old name): the
/// refresh fails as a whole, and its text says where the error starts and which column to use
/// (G124).
#[test]
fn a_failing_query_names_the_step_where_its_error_starts() {
    let dir = TempDir::new("engine-refresh-m-error-step");
    let m = "let\n    Source = #table({\"Qty\"}, {{1}}),\n    \
             Renamed = Table.RenameColumns(Source, {{\"Qty\", \"Quantity\"}}),\n    \
             Selected = Table.SelectColumns(Renamed, {\"Qty\"})\nin\n    Selected";
    let mut s = project_with_query(&dir, &["Qty"], m);
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("nothing was refreshed"), "{e}");
    assert!(e.contains("table 'Sales'"), "{e}");
    assert!(e.contains("at step `Selected`"), "{e}");
    assert!(e.contains("Table.SelectColumns"), "{e}");
    assert!(e.contains("closest column is `Quantity`"), "{e}");
    assert!(!snapshot_file(&s).exists(), "{e}");
}

/// The error value of a type change over text, read by a later step, is where the error starts:
/// the refresh's text names that step, its 0-based row, its column and the value the step read
/// (G124).
#[test]
fn a_failing_query_names_the_row_column_and_value_of_its_error_value() {
    let dir = TempDir::new("engine-refresh-m-error-cell");
    let m = "let\n    Source = #table({\"Qty\", \"Ref\"}, {{\"2\", \"a\"}, {\"x\", \"b\"}}),\n    \
             Typed = Table.TransformColumnTypes(Source, {{\"Qty\", type number}}),\n    \
             Kept = Table.SelectRows(Typed, each [Qty] > 1)\nin\n    Kept";
    let mut s = project_with_query(&dir, &["Qty", "Ref"], m);
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(
        e.contains("at step `Typed`, row 1 (0-based), column `Qty`, value \"x\""),
        "{e}"
    );
    assert!(
        e.contains(
            "suggestion: The step changes a column's type (`Qty`), but the value \"x\" is not a Number"
        ),
        "{e}"
    );
    assert!(!snapshot_file(&s).exists(), "{e}");
}

/// A key that matches no row fails at the lookup's step, though an earlier step holds an error
/// value: the refresh names the lookup, not the error value it did not read (G124).
#[test]
fn a_failing_lookup_is_named_and_not_an_earlier_error_value() {
    let dir = TempDir::new("engine-refresh-m-error-key");
    let m = "let\n    Source = #table({\"Qty\", \"Ref\"}, {{\"x\", \"a\"}}),\n    \
             Typed = Table.TransformColumnTypes(Source, {{\"Qty\", type number}}),\n    \
             Looked = Typed{[Ref = \"z\"]}\nin\n    Looked";
    let mut s = project_with_query(&dir, &["Qty", "Ref"], m);
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("The key didn't match any rows"), "{e}");
    assert!(e.contains("at step `Looked`"), "{e}");
    assert!(!e.contains("at step `Typed`"), "{e}");
}

/// A query that reads a file with no `data_root` keeps its text and its hint: it is not an M
/// error the query raised, so no context follows it (G124).
#[test]
fn a_query_without_a_data_root_keeps_its_text_and_hint() {
    let dir = TempDir::new("engine-refresh-m-error-file");
    let m = "let\n    Source = Csv.Document(File.Contents(\"gone.csv\")),\n    \
             Promoted = Table.PromoteHeaders(Source)\nin\n    Promoted";
    let mut s = project_with_query(&dir, &["Qty"], m);
    let e = s.execute("model.refresh", &json!({})).unwrap_err();
    assert!(e.contains("table 'Sales'"), "{e}");
    assert!(
        e.contains("file access is disabled (no file root was given)"),
        "{e}"
    );
    assert!(
        e.contains("pass `data_root` (the folder they are in, or a parent) to allow it"),
        "{e}"
    );
    assert!(!e.contains("— at step"), "no context for it: {e}");
}

/// The folder allowed for one refresh stays allowed while the file is open; a refresh that failed
/// allows nothing.
#[test]
fn the_folder_of_a_refresh_is_kept_for_the_next() {
    let dir = TempDir::new("engine-refresh-root-kept");
    let m = "let\n    Source = Csv.Document(File.Contents(\"qty.csv\")),\n    \
             Promoted = Table.PromoteHeaders(Source)\nin\n    Promoted";
    let mut s = project_with_query(&dir, &["Qty"], m);
    let root = json!({"data_root": dir.path()});
    s.execute("model.refresh", &root).unwrap_err();
    assert!(s.data_root.is_none());
    std::fs::write(dir.join("qty.csv"), "Qty\n1\n2\n").unwrap();
    s.execute("model.refresh", &root).unwrap();
    let v = s.execute("model.refresh", &json!({"full": true})).unwrap();
    assert_eq!(v["tables"][0]["rows"], 2, "{v}");
}

/// A file that does not exist under `data_root` is the query's own DataSource.Error: the refresh
/// says where it starts and suggests checking the path (G124).
#[test]
fn a_missing_file_under_the_data_root_names_its_step() {
    let dir = TempDir::new("engine-refresh-m-error-gone");
    let m = "let\n    Source = Csv.Document(File.Contents(\"gone.csv\")),\n    \
             Promoted = Table.PromoteHeaders(Source)\nin\n    Promoted";
    let mut s = project_with_query(&dir, &["Qty"], m);
    let e = s
        .execute("model.refresh", &json!({"data_root": dir.path()}))
        .unwrap_err();
    assert!(e.contains("Could not find") && e.contains("gone.csv"), "{e}");
    assert!(e.contains("at step `Source`"), "{e}");
    assert!(
        e.contains("suggestion: The file or folder") && e.contains("cannot be read"),
        "{e}"
    );
    assert!(!snapshot_file(&s).exists(), "{e}");
}

#[test]
fn a_databricks_token_entered_for_the_host_comes_before_the_environments() {
    let dir = TempDir::new("engine-refresh-stored-token");
    let server = FakeServer::start(warehouse());
    let mut s = project(&dir);
    connect(&mut s, &server, "env-token-not-this-workspace");
    let e = s
        .execute("model.refresh", &json!({"allow_connectors": ["databricks"]}))
        .unwrap_err();
    assert!(e.contains("401"), "{e}");
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "databricks", "server": HOST, "token": "engine-test-token-0000"}),
    );
    let r = run(
        &mut s,
        "model.refresh",
        json!({"allow_connectors": ["databricks"]}),
    );
    assert_eq!(r["tables"][0]["rows"], 3, "{r}");
}

/// A file that changed since it was imported: the values that no longer read as their column's type are
/// blank, and the refresh says so, of a text file as of a workbook's or any other query.
#[test]
fn a_refresh_says_which_values_no_longer_read_as_their_type() {
    let dir = TempDir::new("engine-refresh-unread");
    let file = dir.join("sales.csv");
    std::fs::write(&file, "Qty,Ref\n2,a\n3,b\n").unwrap();
    let source = format!("Csv.Document(File.Contents(\"{}\"))", file.display());
    let typed = |rows: &str| {
        format!(
            "let\n    Source = {source},\n    Headers = Table.PromoteHeaders({rows}),\n    \
             Typed = Table.TransformColumnTypes(Headers, {{{{\"Qty\", Int64.Type}}}})\nin\n    Typed"
        )
    };
    // read as it streams, and evaluated step by step
    for (name, rows) in [("a", "Source"), ("b", "Table.SelectRows(Source, each true)")] {
        std::fs::write(&file, "Qty,Ref\n2,a\n3,b\n").unwrap();
        let project = TempDir::new(&format!("engine-refresh-unread-{name}"));
        let mut s = project_with_query(&project, &["Qty", "Ref"], &typed(rows));
        let data = json!({"data_root": dir.path()});
        let r = run(&mut s, "model.refresh", data.clone());
        assert_eq!(r["warnings"], json!([]), "{r}");
        std::fs::write(&file, "Qty,Ref\n2,a\nsoon,b\nn/a,c\n4,d\n").unwrap();
        // said again as long as the file stays so, though its rows are not read again
        for reused in [false, true] {
            let r = run(&mut s, "model.refresh", data.clone());
            assert_eq!(r["tables"][0]["reused"] == true, reused, "{r}");
            let said = r["warnings"][0].as_str().unwrap_or_default();
            assert!(said.contains("'Sales'") && said.contains("`Qty` (2)"), "{r}");
            assert_eq!(r["tables"][0]["rows"], 4);
        }
    }
}

/// G518: a source that comes back with its header alone empties the table, in a project as in a PBIX, and the
/// refresh says so once, with the rows there were.
#[test]
fn a_refresh_that_empties_a_table_says_so() {
    let dir = TempDir::new("engine-refresh-emptied");
    let file = dir.join("sales.csv");
    let m = format!(
        "Table.PromoteHeaders(Csv.Document(File.Contents(\"{}\")))",
        file.display()
    );
    for pbix in [false, true] {
        std::fs::write(&file, "Qty,Ref\n2,a\n3,b\n").unwrap();
        let project = TempDir::new(&format!("engine-refresh-emptied-{pbix}"));
        let mut s = project_with_query(&project, &["Qty", "Ref"], &m);
        let data = json!({"data_root": dir.path()});
        run(&mut s, "model.refresh", data.clone());
        if pbix {
            let path = project.join("s.pbix").display().to_string();
            run(&mut s, "file.save_as", json!({"path": path}));
        }
        std::fs::write(&file, "Qty,Ref\n").unwrap();
        let r = run(&mut s, "model.refresh", data.clone());
        assert_eq!(r["tables"][0]["rows"], 0, "{r}");
        let said = r["warnings"].to_string();
        assert!(said.contains("'Sales'") && said.contains("it had 2 rows"), "{r}");
        std::fs::write(&file, "Ref,Qty\n").unwrap();
        let r = run(&mut s, "model.refresh", data);
        assert!(!r["warnings"].to_string().contains("it had"), "{r}");
    }
}

/// G438, G916: a project's tables, loaded, wait in a temporary file once they are large, and those a refresh keeps
/// too. The rows are those of the query to the cell, on a disk that takes them or not, no file is left, and what a
/// question reads of them is held once.
#[test]
fn large_tables_of_a_project_wait_on_the_disk() {
    use crate::preview::memory::TEST_SPILL_DIR;
    use crate::refresh_rows::SHELVED;

    const ROWS: usize = 90_000;
    let dir = TempDir::new("project-aside");
    let (data, waits) = (dir.join("data"), dir.join("waits"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&waits).unwrap();
    let query = |file: &str| {
        format!(
            "let Source = Csv.Document(File.Contents(\"{file}\"), [Delimiter=\",\", Encoding=65001]), \
             Promoted = Table.PromoteHeaders(Source, [PromoteAllScalars=true]), \
             Typed = Table.TransformColumnTypes(Promoted, {{{{\"Id\", Int64.Type}}, {{\"Name\", type text}}, \
             {{\"Paid\", Currency.Type}}, {{\"Rate\", type number}}, {{\"Day\", type date}}}}, \"en-US\") in Typed"
        )
    };
    let types = [
        ("Id", "int64"),
        ("Name", "string"),
        ("Paid", "decimal"),
        ("Rate", "double"),
        ("Day", "dateTime"),
    ];
    for (file, k) in [("a.csv", 1), ("b.csv", 7)] {
        let mut s = String::from("Id,Name,Paid,Rate,Day\n");
        for i in 0..ROWS {
            // (blanks, texts the model holds as one, trailing blanks it drops)
            let name = match i % 9 {
                0 => String::new(),
                1 => "Same".into(),
                2 => "SAME ".into(),
                // (that the compressor leaves longer than what stays in memory)
                _ => format!("name {:x}", ((i * k) as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)),
            };
            let (paid, day) = (i * 7919 % 100_003, 1 + i % 28);
            s.push_str(&format!(
                "{},{name},{paid}.25,{}.5,2024-02-{day:02}\n",
                i as u64 * k as u64 * 10_007,
                i % 77
            ));
        }
        std::fs::write(data.join(file), s).unwrap();
    }
    let made = |to: &std::path::Path, name: &str| {
        TEST_SPILL_DIR.with(|d| *d.borrow_mut() = Some(to.to_path_buf()));
        let mut s = Session::new();
        run(&mut s, "model.new", json!({"name": name}));
        for (table, file) in [("A", "a.csv"), ("B", "b.csv")] {
            let part = json!({"source_type": "m", "expression": query(file)});
            run(&mut s, "table.add", json!({"name": table, "partition": part}));
            for (column, data_type) in types {
                let column = json!({"table": table, "name": column, "data_type": data_type});
                run(&mut s, "column.add", column);
            }
        }
        let twice = json!({"table": "A", "name": "Twice", "data_type": "int64", "expression": "A[Id] * 2"});
        run(&mut s, "column.add", twice);
        run(
            &mut s,
            "project.new",
            json!({"dir": dir.join(name), "name": name}),
        );
        let mut on_disk = Vec::new();
        for tables in [json!(["A", "B"]), json!(["B"])] {
            SHELVED.with(|b| b.set(0));
            let params = json!({"tables": tables, "data_root": data, "full": true});
            run(&mut s, "model.refresh", params);
            on_disk.push(SHELVED.with(std::cell::Cell::get) > 0);
        }
        let file = snapshot_file(&s);
        let own = read_own(&file).unwrap().snapshot;
        for (table, file) in [("A", "a.csv"), ("B", "b.csv")] {
            // the cells as the M evaluator gives them, one by one
            let opts = bicraft_data::SourceOptions {
                file_roots: vec![data.clone()],
                ..bicraft_data::SourceOptions::default()
            };
            let want = bicraft_data::m::load_m_with(&query(file), &opts).unwrap();
            let got = own.table(table).unwrap();
            for c in want.columns() {
                let there = got.column(&c.name).unwrap();
                assert_eq!(there.data_type, c.data_type, "{table}[{}]", c.name);
                let want = crate::datasrc::stored_values(s.model.as_ref().unwrap(), true, &c.values);
                assert!(there.rows().unwrap().to_vec() == want, "{table}[{}]", c.name);
            }
        }
        let asked = "EVALUATE ROW(\"a\", SUM(A[Twice]), \"b\", SUM(B[Id]), \"c\", DISTINCTCOUNT(B[Name]))";
        let answer = eval(&mut s, asked)["results"][0]["rows"][0].clone();
        TEST_SPILL_DIR.with(|d| *d.borrow_mut() = None);
        (on_disk, answer)
    };
    let ((aside, a), (held, b)) = (made(&waits, "Aside"), made(&dir.join("none"), "Held"));
    assert_eq!((aside, held), (vec![true, true], vec![false, false]));
    assert_eq!(a, b);
    let ids = (0..ROWS as u64).sum::<u64>() * 10_007;
    assert_eq!((&a["[a]"], &a["[b]"]), (&json!(2 * ids), &json!(7 * ids)), "{a}");
    assert_eq!(std::fs::read_dir(&waits).unwrap().count(), 0);
}

/// A project of Sales rows and of the calculated columns `columns` of Sales, with no source to reach.
fn sales_with(dir: &TempDir, columns: &[(&str, &str, &str)]) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let m = "#table(type table [Day = date, Region = text, Amount = Int64.Type], \
             {{#date(2024, 3, 1), \"North\", 10}, {#date(2024, 7, 9), \"South\", 5}, \
             {#date(2025, 2, 2), \"North\", 7}, {#date(2025, 2, 2), \"North\", 7}})";
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": m}]}),
    );
    for (name, data_type, e) in columns {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": data_type, "expression": e}),
        );
    }
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Shop"}));
    s
}

/// A calculated table on the one side of a fact reads a calculated column of that fact: the column, then the table, then
/// what reads both are computed by one refresh. Two rows of the fact are equal, so that no column tells its rows.
#[test]
fn a_refresh_computes_a_fact_column_before_the_calculated_table_it_leads_to() {
    let dir = TempDir::new("engine-refresh-led");
    let mut s = sales_with(
        &dir,
        &[
            (
                "In region",
                "int64",
                "CALCULATE(SUM(Sales[Amount]), ALLEXCEPT(Sales, Sales[Region]))",
            ),
            ("Size", "string", "IF(Sales[In region] > 6, \"big\", \"small\")"),
            (
                "Before",
                "int64",
                "VAR d = Sales[Day] RETURN CALCULATE(SUM(Sales[Amount]), ALL(Sales), Sales[Size] = \"big\", Sales[Day] < d)",
            ),
            // (its row is a filter on every column but the amount, and but itself)
            (
                "At 7",
                "int64",
                "CALCULATE(SUM(Sales[Amount]), Sales[Amount] = 7)",
            ),
        ],
    );
    run(
        &mut s,
        "table.import",
        json!({"name": "Places",
               "dax": "ADDCOLUMNS(DISTINCT(Sales[Region]), \"Big\", CALCULATE(COUNTROWS(Sales), Sales[Size] = \"big\"))"}),
    );
    run(
        &mut s,
        "relationship.add",
        json!({"from": "Sales[Region]", "to": "Places[Region]"}),
    );
    let r = run(&mut s, "model.refresh", json!({}));
    assert_eq!(r["not_computed"], json!([]), "{r}");
    let q = eval(
        &mut s,
        "EVALUATE ROW(\"most\", MAX(Sales[In region]), \"least\", MIN(Sales[In region]), \"big\", SUM(Places[Big]), \"before\", MAX(Sales[Before]), \"at 7\", SUM(Sales[At 7]))",
    );
    let row = &q["results"][0]["rows"][0];
    assert_eq!(
        [
            &row["[most]"],
            &row["[least]"],
            &row["[big]"],
            &row["[before]"],
            &row["[at 7]"]
        ],
        [&json!(24), &json!(5), &json!(3), &json!(10), &json!(28)],
        "{q}"
    );
}

/// A calculated column declared as text holds the whole numbers its formula gives, written as text.
#[test]
fn a_text_column_takes_the_whole_numbers_of_its_formula() {
    let dir = TempDir::new("engine-refresh-number-as-text");
    let mut s = sales_with(&dir, &[("Twice", "string", "Sales[Amount] * 2")]);
    let r = run(&mut s, "model.refresh", json!({}));
    assert_eq!(r["not_computed"], json!([]), "{r}");
    let q = eval(
        &mut s,
        "EVALUATE ROW(\"kept\", COUNTROWS(FILTER(Sales, Sales[Twice] = FORMAT(Sales[Amount] * 2, \"0\"))), \"all\", COUNTROWS(Sales))",
    );
    let row = &q["results"][0]["rows"][0];
    assert_eq!(row["[kept]"], row["[all]"], "{q}");
}

/// A refresh that could not compute a column says that it is incomplete, and names the column.
#[test]
fn a_refresh_that_lacks_a_column_says_so() {
    let dir = TempDir::new("engine-refresh-lacking");
    let mut s = sales_with(&dir, &[("Plain", "int64", "Sales[Amount] + 1")]);
    let t = s.model.as_mut().unwrap().table_mut("Sales").unwrap();
    for c in t.columns.iter_mut().filter(|c| c.name == "Plain") {
        c.expression = Some("Sales[Plain] + 1".into());
    }
    let r = run(&mut s, "model.refresh", json!({}));
    assert_eq!(r["not_computed"][0]["column"], "Plain", "{r}");
    let said = |w: &Value| {
        w.as_str()
            .is_some_and(|w| w.contains("incomplete") && w.contains("'Sales'[Plain]"))
    };
    assert!(r["warnings"].as_array().unwrap().iter().any(said), "{r}");
}
