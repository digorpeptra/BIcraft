//! Checks against a real OpenSearch, only when `BICRAFT_OPENSEARCH_TEST_SERVER` (`host:port`, HTTPS),
//! `BICRAFT_OPENSEARCH_USER` and `BICRAFT_OPENSEARCH_PASSWORD` are set, with
//! `BICRAFT_OPENSEARCH_TRUST_SERVER_CERTIFICATE=1` for its own certificate (docs/formats/opensearch.md). The index they need
//! is made from values written here, and dropped at the end.

use std::sync::Arc;

use bicraft_data::SourceOptions;
use bicraft_data::connect::{Arg, Connector, Connectors, RemoteQuery, RemoteValue};
use bicraft_opensearch::{Credential, FUNCTION, OpenSearchConnector, Password, Settings};
use serde_json::{Value, json};

#[path = "../../../testsupport/folded_live.rs"]
mod folded_live;

const INDEX: &str = "bicraft-sales";
const ROWS: usize = 250;

struct Real {
    host: String,
    port: u16,
    user: String,
    password: String,
}

fn real() -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_OPENSEARCH_TEST_SERVER"),
        var(bicraft_opensearch::USER_ENV),
        var(bicraft_opensearch::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_OPENSEARCH_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return None;
    };
    let (host, port) = server.split_once(':').unwrap();
    Some(Real {
        host: host.into(),
        port: port.parse().unwrap(),
        user,
        password,
    })
}

impl Real {
    fn send(&self, method: &str, path: &str, body: &str) -> Value {
        use base64::Engine as _;
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .disable_verification(true)
            .build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .http_status_as_error(false)
            .tls_config(tls)
            .build()
            .into();
        let basic =
            base64::engine::general_purpose::STANDARD.encode(format!("{}:{}", self.user, self.password));
        let url = format!("https://{}:{}/{path}", self.host, self.port);
        let request = ureq::http::Request::builder()
            .method(method)
            .uri(url)
            .header("Authorization", format!("Basic {basic}"))
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .unwrap();
        let text = agent.run(request).unwrap().body_mut().read_to_string().unwrap();
        serde_json::from_str(&text).unwrap_or(Value::Null)
    }

    fn connector(&self) -> Arc<OpenSearchConnector> {
        let (user, password) = (self.user.clone(), self.password.clone());
        let credential = move |_: &str| {
            Ok(Credential::Basic {
                user: user.clone(),
                password: Password::new(&password),
            })
        };
        let settings = Settings {
            fetch_size: 40,
            ..Settings::from_env().unwrap()
        };
        Arc::new(OpenSearchConnector::new(Arc::new(credential), settings))
    }

    /// The index, `ROWS` documents of every type the connector reads, some without values.
    fn fill(&self) {
        self.send("DELETE", INDEX, "");
        let mapping = json!({"mappings": {"properties": {
            "id": {"type": "integer"}, "code": {"type": "keyword"}, "words": {"type": "text"}, "big": {"type": "long"},
            "price": {"type": "double"}, "paid": {"type": "boolean"}, "at": {"type": "date"},
            "address": {"properties": {"city": {"type": "keyword"}}}, "ip": {"type": "ip"}}}});
        let made = self.send("PUT", INDEX, &mapping.to_string());
        assert_eq!(made["acknowledged"], json!(true), "{made}");
        let mut bulk = String::new();
        for i in 0..ROWS {
            let mut doc = json!({"id": i, "code": format!("K{}", i % 7), "words": format!("Blue chair {}", i % 5),
                "big": 9_007_199_254_740_993_i64 + i as i64, "price": i as f64 / 8.0 - 4.0, "paid": i % 3 == 0,
                "at": format!("2026-0{}-1{}T10:20:30.{:03}Z", i % 9 + 1, i % 10, i % 1000),
                "address": {"city": (["Paris", "paris", "Évry", "100%", "a'b_c"][i % 5])}, "ip": "10.0.0.1"});
            if i % 11 == 0 {
                for k in ["code", "price", "paid", "at", "address"] {
                    doc.as_object_mut().unwrap().remove(k);
                }
            }
            bulk.push_str(&format!("{}\n{doc}\n", json!({"index": {"_id": i.to_string()}})));
        }
        let done = self.send("POST", &format!("{INDEX}/_bulk?refresh=true"), &bulk);
        assert_eq!(done["errors"], json!(false), "{done}");
    }
}

#[test]
fn an_index_of_a_real_cluster_is_read_whole_and_folded_steps_answer_as_its_rows() {
    let Some(srv) = real() else { return };
    srv.fill();
    let args = [
        Arg::Text(srv.host.clone()),
        Arg::Number(f64::from(srv.port)),
        Arg::Logical(true),
    ];
    let c = srv.connector();
    let mut source = c.open(FUNCTION, &args).unwrap();
    assert!(source.list(&[]).unwrap().iter().any(|e| e.name == INDEX));
    let q = RemoteQuery {
        table: vec![INDEX.into()],
        ..RemoteQuery::default()
    };
    let read = source.fetch(&q, 10_000).unwrap();
    eprintln!("{:?}\n{:?}", read.columns, read.rows[1]);
    let at = |n: &str| read.columns.iter().position(|c| c.name == n).unwrap();
    let mut ids: Vec<i64> = read
        .rows
        .iter()
        .map(|r| match &r[at("big")] {
            RemoteValue::Int(i) => i - 9_007_199_254_740_993,
            other => panic!("{other:?}"),
        })
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, (0..ROWS as i64).collect::<Vec<_>>());
    let mut connectors = Connectors::new();
    connectors.push(c);
    let options = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let table = format!(
        "{FUNCTION}(\"{}\", {}, true){{[Name=\"{INDEX}\"]}}[Data]",
        srv.host, srv.port
    );
    // (sorted: an index has no order of its own)
    folded_live::steps_answer_as_over_the_rows(&table, &options, STEPS);
    srv.send("DELETE", INDEX, "");
}

const STEPS: &[&str] = &[
    "Table.Sort(T, {\"id\"})",
    "Table.Sort(Table.SelectColumns(T, {\"id\", \"address.city\"}), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [code] = \"K3\"), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [code] <> \"K3\"), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [code] = null), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [code] <> null), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [address.city] = \"Paris\"), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [address.city] = \"a'b_c\"), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [address.city] > \"a\"), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [words] = \"Blue chair 2\"), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [price] > 10), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [price] <= -1.5), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each not ([price] > 10)), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [id] >= 240 or [id] = 3), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [paid] = true), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [paid] = false), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each List.Contains({1, 5, 300}, [id])), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each Text.StartsWith([address.city], \"P\")), {\"id\"})",
    "Table.Sort(Table.SelectRows(T, each [at] <> null and [at] >= #datetime(2026, 5, 1, 0, 0, 0)), {\"id\"})",
    "Table.FirstN(Table.Sort(T, {{\"id\", Order.Descending}}), 7)",
    "Table.Sort(Table.Group(T, {\"code\"}, {{\"n\", each Table.RowCount(_), Int64.Type}, {\"s\", each List.Sum([id]), type number}}), {\"code\"})",
    "#table({\"n\"}, {{Table.RowCount(T)}})",
];
