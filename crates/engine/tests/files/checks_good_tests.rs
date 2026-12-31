//! Files and queries known to be good get no finding they do not deserve: the built-in templates, and
//! the M that Get data writes. (Their DAX: `dax_false_alarms_tests`.)

use bicraft_data::m::navigate as n;
use bicraft_engine::Session;
use serde_json::{Value, json};

/// The overlaps of the templates that are real: a table in front of a slicer (docs/gaps-open.md, G680), and
/// those drawn on purpose, buttons over a map that fills the page and a small chart in the empty corner of a large one.
const KNOWN: &[(&str, &str)] = &[
    ("cash-flow", "Receivables"),
    ("coffee", "Where from"),
    ("annual-letter", "The result"),
];

/// The rules of `model.analyze` on what cannot work, which no template is to break.
const SOUND: &[&str] = &[
    "MODEL_DUPLICATE_ACTIVE_RELATIONSHIP",
    "MODEL_AMBIGUOUS_FILTER_PATH",
    "MODEL_RELATIONSHIP_KEY_TYPES",
    "MODEL_RELATIONSHIP_ONE_SIDE_REPEATS",
    "MODEL_RELATIONSHIP_WITHOUT_MATCH",
    "MODEL_DAX_VALUE_NOT_IN_DATA",
    "MODEL_SORT_BY_CYCLE",
    "MODEL_SORT_BY_SEVERAL_VALUES",
    "REMOVE_ROLES_WITH_NO_MEMBERS",
];

#[test]
fn templates_get_no_undeserved_warning() {
    let mut out = Vec::new();
    let ids = bicraft_templates::ids();
    std::thread::scope(|scope| {
        let half = ids.len().div_ceil(2);
        let runs: Vec<_> = ids
            .chunks(half)
            .map(|ids| scope.spawn(move || ids.iter().flat_map(|id| warnings(id)).collect::<Vec<_>>()))
            .collect();
        for r in runs {
            out.extend(r.join().unwrap());
        }
    });
    assert!(out.is_empty(), "{}", out.join("\n"));
}

fn warnings(id: &str) -> Vec<String> {
    let mut s = Session::new();
    let new = json!({"id": id, "lang": "en", "as_of": "2026-12-10"});
    s.execute("template.new", &new).unwrap();
    let mut out = Vec::new();
    let v = s.execute("model.validate", &json!({})).unwrap();
    for list in [
        &v["objects_with_diagnostics"],
        &v["m"]["objects_with_diagnostics"],
        &v["references"]["invalid"],
        &v["warnings"],
    ] {
        out.extend(
            list.as_array()
                .into_iter()
                .flatten()
                .map(|x| format!("{id}: {x}")),
        );
    }
    let v = s.execute("model.analyze", &json!({"rule_ids": SOUND})).unwrap();
    out.extend(
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| format!("{id}: {x}")),
    );
    let v = s.execute("report.validate", &json!({"values": true})).unwrap();
    assert_eq!(v["values_not_checked"], Value::Null, "{id}");
    for i in v["issues"].as_array().unwrap() {
        if !KNOWN.iter().any(|(t, page)| *t == id && i["page"] == *page) {
            out.push(format!("{id}: {i}"));
        }
    }
    out
}

/// The M of every connector of Get data, and each library function with the arguments it is
/// documented to take, names nothing unknown.
#[test]
fn the_m_that_get_data_writes_is_known() {
    let (sv, db, url) = ("host.example.com", "shop", "https://host.example.com/x");
    let q = Some("select 1");
    let list: Vec<String> = vec![
        n::pdf_source("C:\\a.pdf"),
        n::script_source("R.Execute", "a <- 1"),
        n::script_source("Python.Execute", "a = 1"),
        n::access_source("C:\\a.accdb"),
        n::sqlite_source("C:\\a.db"),
        n::duckdb_source("C:\\a.duckdb"),
        n::sql_source(sv, db, None),
        n::sql_source(sv, db, q),
        n::postgres_source(sv, db, q),
        n::mysql_source(sv, db, q),
        n::datamarts_source(sv),
        n::fabric_sql_source("w", db),
        n::synapse_source("w", "p", db),
        n::amazon_redshift_source(sv, db),
        n::db2_source(sv, db, q),
        n::informix_source(sv, db, q),
        n::hana_source(sv, q),
        n::oracle_source(sv, q),
        n::spark_source(sv, true, true),
        n::impala_source(sv),
        n::hive_llap_source(sv, db, true),
        n::azure_hive_llap_source(sv, db),
        n::mariadb_source(sv, Some(db)),
        n::vertica_source(sv, db),
        n::datavirtuality_source(sv, db),
        n::netezza_source(sv, db),
        n::exasol_source(sv, true),
        n::clickhouse_source(sv, 8443, Some(db)),
        n::kusto_source(sv, Some(db)),
        n::resource_graph_source("Resources", None, None, None, true),
        n::cosmosdb_source(url, Some(db), None),
        n::active_directory_source("example.com"),
        n::cosmosdb_v2_source(sv),
        n::delta_sharing_source(url),
        n::fhir_source(url, None),
        n::snowflake_source(sv, "W", Some("R")),
        n::databricks_source(sv, "/sql"),
        n::starburst_source(sv, 443, Some("c")),
        n::starburst_aad_source(sv, 443, Some("c")),
        n::amazon_athena_source("d"),
        n::opensearch_source("OpenSearchProject.Contents", sv, 9200, true),
        n::opensearch_source("AmazonOpenSearchService.Contents", sv, 9200, true),
        n::elasticsearch_source(url, None),
        n::atscale_source(sv),
        n::analysis_services_source(sv, Some(db)),
        n::bigquery_source(Some("p")),
        n::salesforce_source(false, url, None),
        n::salesforce_source(true, url, None),
        n::odbc_source("dsn=a", None),
        n::odbc_source("dsn=a", q),
        n::oledb_source("provider=a", None),
        n::oledb_source("provider=a", q),
        n::web_contents(url),
        n::sharepoint_files_source(url),
        n::hdfs_files_source(url),
        n::google_sheets_source(url),
        n::google_analytics_source(),
        n::sharepoint_tables_source(url),
        n::odata_source(url),
        n::cds_source(url),
        n::business_central_source("Production", None),
        n::dynamics_nav_source(url, "c"),
        n::bc_on_premises_source(url, "c"),
        n::intune_source(url, Some(3)),
        n::cognite_source("p", None),
        n::outlook_calendar_source(true, true),
    ];
    let mut s = Session::new();
    let mut flagged = Vec::new();
    let mut check = |m: &str| {
        let v = s.execute("m.validate", &json!({"expression": m})).unwrap();
        if v["diagnostics"] != json!([]) {
            flagged.push(format!("{m}: {}", v["diagnostics"]));
        }
    };
    list.iter().for_each(|m| check(m));
    for f in bicraft_mlang::functions() {
        for count in [f.required(), f.params.len()] {
            check(&format!("{}({})", f.name, vec!["null"; count].join(", ")));
        }
    }
    bicraft_mlang::constants().iter().for_each(|c| check(c.name));
    assert!(flagged.is_empty(), "{}", flagged.join("\n"));
}

/// What a measure reads through a function of the model is not told by its dependencies: the check of the
/// visuals does not say that a field leaves such a measure alone.
#[test]
fn a_measure_that_reads_its_table_through_a_function_is_filtered() {
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    run("model.new", json!({"name": "Shop"}));
    for (name, csv) in [
        ("Product", "Key,Category\n1,Boats\n2,Gear\n"),
        ("Sales", "Key,Amount\n1,10\n2,5\n"),
        ("Store", "Store\nLyon\n"),
    ] {
        run("table.import", json!({"name": name, "csv": csv}));
    }
    run(
        "relationship.add",
        json!({"from": "Sales[Key]", "to": "Product[Key]"}),
    );
    run(
        "function.add",
        json!({"name": "Shop.Total", "expression": "() => SUM(Sales[Amount])"}),
    );
    let dax = "Shop.Total() / COUNTROWS(Store)";
    run(
        "measure.add",
        json!({"table": "Store", "name": "By store", "expression": dax}),
    );
    run("report.new", json!({"pages": ["One"]}));
    let mut visual = |x: u32, field: &str| {
        let fields =
            json!([{"role": "Values", "field": "Product[Category]"}, {"role": "Values", "field": field}]);
        run(
            "visual.add",
            json!({"page": "One", "visual_type": "tableEx", "x": x, "y": 0, "width": 300,
                                 "height": 300, "fields": fields}),
        );
    };
    visual(0, "[By store]");
    visual(400, "Count(Store[Store])");
    let v = run("report.validate", json!({"values": true})).to_string();
    assert!(!v.contains("does not filter [By store]"), "{v}");
    assert!(v.contains("does not filter Store[Store]"), "{v}");
}
