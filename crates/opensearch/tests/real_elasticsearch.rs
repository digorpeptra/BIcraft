//! Checks against a real Elasticsearch, only when `BICRAFT_ELASTICSEARCH_TEST_SERVER` (`host:port`, HTTPS),
//! `BICRAFT_ELASTICSEARCH_USER` and `BICRAFT_ELASTICSEARCH_PASSWORD` are set, with
//! `BICRAFT_ELASTICSEARCH_TRUST_SERVER_CERTIFICATE=1` for its own certificate (`oracles/real-servers/elasticsearch.sh`,
//! docs/formats/opensearch.md). The index they need is made from values written here, and dropped at the end.

use std::sync::Arc;

use bicraft_data::SourceOptions;
use bicraft_data::connect::{Arg, Connector, Connectors, RemoteQuery, RemoteRows, RemoteValue};
use bicraft_opensearch::elastic::{self, ElasticsearchConnector, FUNCTION};
use bicraft_opensearch::{Credential, Password, Settings};
use serde_json::{Value, json};

#[path = "../../../testsupport/folded_live.rs"]
mod folded_live;

const INDEX: &str = "bicraft-sales";
const ROWS: usize = 250;

struct Real {
    url: String,
    user: String,
    password: String,
}

fn real() -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(server), Some(user), Some(password)) = (
        var("BICRAFT_ELASTICSEARCH_TEST_SERVER"),
        var(elastic::USER_ENV),
        var(elastic::PASSWORD_ENV),
    ) else {
        eprintln!("note: BICRAFT_ELASTICSEARCH_TEST_SERVER, _USER or _PASSWORD is unset; skipped");
        return None;
    };
    Some(Real {
        url: format!("https://{server}"),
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
        let url = format!("{}/{path}", self.url);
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

    fn connector(&self) -> Arc<ElasticsearchConnector> {
        let (user, password) = (self.user.clone(), self.password.clone());
        let credential = move |_: &str| {
            Ok(Credential::Basic {
                user: user.clone(),
                password: Password::new(&password),
            })
        };
        let settings = Settings {
            fetch_size: 40,
            ..Settings::elasticsearch_from_env().unwrap()
        };
        Arc::new(ElasticsearchConnector::new(Arc::new(credential), settings))
    }

    fn read(&self, key_column: Option<&str>) -> RemoteRows {
        let mut args = vec![Arg::Text(self.url.clone())];
        args.extend(key_column.map(|k| Arg::Text(k.into())));
        let mut source = self.connector().open(FUNCTION, &args).unwrap();
        assert!(source.list(&[]).unwrap().iter().any(|e| e.name == INDEX));
        let q = RemoteQuery {
            table: vec![INDEX.into()],
            ..RemoteQuery::default()
        };
        source.fetch(&q, 10_000).unwrap()
    }

    /// The index, `ROWS` documents of every type the connector reads, some without values.
    fn fill(&self) {
        self.send("DELETE", INDEX, "");
        let mapping = json!({"mappings": {"properties": {
            "id": {"type": "integer"}, "code": {"type": "keyword"}, "words": {"type": "text"}, "big": {"type": "long"},
            "price": {"type": "double"}, "paid": {"type": "boolean"}, "at": {"type": "date"},
            "address": {"properties": {"city": {"type": "keyword"}}}, "ip": {"type": "ip"},
            "small": {"type": "short"}, "ratio": {"type": "float"}}}});
        let made = self.send("PUT", INDEX, &mapping.to_string());
        assert_eq!(made["acknowledged"], json!(true), "{made}");
        let mut bulk = String::new();
        for i in 0..ROWS {
            let mut doc = json!({"id": i, "code": format!("K{}", i % 7), "words": format!("Blue chair {}", i % 5),
                "big": 9_007_199_254_740_993_i64 + i as i64, "price": i as f64 / 8.0 - 4.0, "paid": i % 3 == 0,
                "at": format!("2026-0{}-1{}T10:20:30.{:03}Z", i % 9 + 1, i % 10, i % 1000),
                "address": {"city": (["Paris", "paris", "Évry", "100%", "a'b_c"][i % 5])}, "ip": "10.0.0.1",
                "small": i % 100, "ratio": 0.5});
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
    let read = srv.read(None);
    eprintln!("{:?}\n{:?}", read.columns, read.rows[1]);
    let at = |r: &RemoteRows, n: &str| r.columns.iter().position(|c| c.name == n).unwrap();
    let big = |r: &RemoteRows| -> Vec<i64> {
        let i = at(r, "big");
        let mut ids: Vec<i64> = r
            .rows
            .iter()
            .map(|r| match &r[i] {
                RemoteValue::Int(i) => i - 9_007_199_254_740_993,
                other => panic!("{other:?}"),
            })
            .collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(big(&read), (0..ROWS as i64).collect::<Vec<_>>());
    // the documents' identifiers come through the search API, with the SQL API's values beside them
    let keyed = srv.read(Some("doc"));
    assert_eq!(big(&keyed), (0..ROWS as i64).collect::<Vec<_>>());
    let (doc, id) = (at(&keyed, "doc"), at(&keyed, "id"));
    for row in &keyed.rows {
        let (RemoteValue::Text(d), RemoteValue::Int(i)) = (&row[doc], &row[id]) else {
            panic!("{row:?}")
        };
        assert_eq!(*d, i.to_string());
    }
    let sorted = |r: &RemoteRows, skip: usize| -> Vec<String> {
        let mut v: Vec<String> = r.rows.iter().map(|r| format!("{:?}", &r[skip..])).collect();
        v.sort_unstable();
        v
    };
    assert_eq!(sorted(&keyed, 1), sorted(&read, 0));
    let mut connectors = Connectors::new();
    connectors.push(srv.connector());
    let options = SourceOptions {
        connectors,
        ..SourceOptions::default()
    };
    let table = format!("{FUNCTION}(\"{}\"){{[Name=\"{INDEX}\"]}}[Data]", srv.url);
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
