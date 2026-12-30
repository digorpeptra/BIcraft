//! Where a server's connectors may connect (`bicraft_data::reach`) holds for the storage a result's
//! links lead to. A binary of its own: the rule is the whole process's.

#[path = "../../../testsupport/fake_databricks.rs"]
mod fake_databricks;

use std::sync::Arc;

use bicraft_data::connect::Connectors;
use bicraft_data::{SourceOptions, m::load_m_with};
use bicraft_databricks::{DatabricksConnector, Settings, Token};
use fake_databricks::{FakeServer, FakeTable, ToArrow, Warehouse};
use serde_json::json;

/// The workspace is allowed, another port of this machine is not: a link that leads there is not
/// followed, and the rows come in the workspace's answer.
#[test]
fn a_link_to_the_machine_that_serves_is_not_followed() {
    let storage = FakeServer::start(Warehouse::default());
    let numbers = FakeTable::new(&[("n", "LONG", "bigint")], vec![vec![json!("7")]]);
    let server = FakeServer::start(Warehouse {
        token: "test-token-0000".into(),
        warehouse_id: "abc123".into(),
        tables: [("a.b.t".to_string(), numbers)].into(),
        arrow: Some(ToArrow(Arc::new(|_, _| Vec::new()))),
        storage: Some(storage.base.clone()),
        ..Warehouse::default()
    });
    let workspace = server.base.trim_start_matches("http://").parse().unwrap();
    bicraft_data::reach::keep_off_this_machine(&[workspace]);
    let provider = Arc::new(|| Token::new("test-token-0000").ok_or_else(String::new));
    let settings = Settings {
        external_links: true,
        ..Settings::default()
    };
    let c = DatabricksConnector::new(provider, settings)
        .with_test_endpoint("dbc-test.cloud.databricks.com", &server.base)
        .unwrap();
    let mut connectors = Connectors::new();
    connectors.push(Arc::new(c));
    let o = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let m = "DatabricksMultiCloud.Catalogs(\"dbc-test.cloud.databricks.com\", \"/sql/1.0/warehouses/abc123\", null)\
             {[Name = \"a\", Kind = \"Database\"]}[Data]{[Name = \"b\", Kind = \"Schema\"]}[Data]{[Name = \"t\", Kind = \"Table\"]}[Data]";
    assert_eq!(load_m_with(m, &o).unwrap().row_count(), 1);
    assert!(storage.requests().is_empty(), "{:?}", storage.requests());
    // the same link where the rule allows it: the storage is asked
    let allowed = storage.base.trim_start_matches("http://").parse().unwrap();
    bicraft_data::reach::keep_off_this_machine(&[workspace, allowed]);
    let _ = load_m_with(m, &o);
    assert!(!storage.requests().is_empty());
}
