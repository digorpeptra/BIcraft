//! Checks against a real storage service (Azurite, Microsoft's MIT-licensed emulator), only when
//! `BICRAFT_AZURE_STORAGE_TEST_SERVER` (`blob host:port,table host:port`) and `BICRAFT_AZURE_STORAGE_KEY` are set, with
//! `BICRAFT_AZURE_STORAGE_ENCRYPT=0` for its plain HTTP (`oracles/real-servers/azurite.sh`,
//! docs/formats/azure-storage.md). The containers and the table it needs are made from values
//! written here, and deleted at the end.

use std::sync::Arc;

use bicraft_azstorage::{
    API_VERSION, AccountKey, AzStorageConnector, Credential, KEY_ENV, Settings, TABLE_API_VERSION, sign,
};
use bicraft_data::connect::{Arg, Connector, RemoteQuery, RemoteRows, RemoteValue};
use serde_json::json;

/// The account `azurite.sh` makes.
const ACCOUNT: &str = "bicraftlive";

const CONTAINER: &str = "bicraft-raw";
const TABLE: &str = "BicraftSales";
/// More entities than the service gives on a page (1,000).
const ENTITIES: usize = 1_050;
/// Names a path, a query string and a signature have to encode.
const NAMES: [&str; 5] = [
    "sales.csv",
    "2026/q1 & q2.CSV",
    "2026/été/100% sûr+net.txt",
    "a=b?c#d.txt",
    "apostrophe's (1).txt",
];

struct Real {
    blob: String,
    table: String,
    /// The account's key, in base64.
    key: String,
    agent: ureq::Agent,
}

fn real() -> Option<Real> {
    let var = |n: &str| std::env::var(n).ok();
    let (Some(v), Some(key)) = (var("BICRAFT_AZURE_STORAGE_TEST_SERVER"), var(KEY_ENV)) else {
        eprintln!("note: BICRAFT_AZURE_STORAGE_TEST_SERVER or _KEY is unset; skipped");
        return None;
    };
    let (blob, table) = v.split_once(',').unwrap();
    let agent = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .build()
        .into();
    Some(Real {
        blob: blob.into(),
        table: table.into(),
        key,
        agent,
    })
}

fn now() -> String {
    jiff::Timestamp::now()
        .strftime("%a, %d %b %Y %H:%M:%S GMT")
        .to_string()
}

impl Real {
    fn signature(&self, text: &str) -> String {
        use base64::Engine as _;
        let key = base64::engine::general_purpose::STANDARD
            .decode(&self.key)
            .unwrap();
        sign::signature(&key, text)
    }

    fn send(&self, url: &str, method: &str, headers: &[(&str, &str)], auth: &str, body: &[u8]) -> u16 {
        let mut r = ureq::http::Request::builder()
            .method(method)
            .uri(url)
            .header("Authorization", format!("SharedKey {ACCOUNT}:{auth}"));
        for (n, v) in headers {
            r = r.header(*n, *v);
        }
        let mut answer = self.agent.run(r.body(body.to_vec()).unwrap()).unwrap();
        let status = answer.status().as_u16();
        if status >= 400 {
            eprintln!(
                "{method} {url}: {status} {:?}",
                answer.body_mut().read_to_string()
            );
        }
        status
    }

    /// A request of the Blob service, signed with its length (the crate signs requests without a body only).
    fn blob(&self, method: &str, path: &str, query: &[(&str, &str)], body: &[u8]) -> u16 {
        let encoded: Vec<String> = path.split('/').map(bicraft_env::encode::url_part).collect();
        let path = format!("/{ACCOUNT}/{}", encoded.join("/"));
        let date = now();
        let mut ms = vec![("x-ms-date", date.as_str()), ("x-ms-version", API_VERSION)];
        if query.is_empty() && method == "PUT" {
            ms.push(("x-ms-blob-type", "BlockBlob"));
        }
        let unsigned = sign::string_to_sign(method, &ms, ACCOUNT, &path, query);
        let start = format!("{method}\n\n\n");
        let length = if body.is_empty() {
            String::new()
        } else {
            body.len().to_string()
        };
        let signed = unsigned.replacen(&start, &format!("{start}{length}"), 1);
        let q: Vec<String> = query.iter().map(|(n, v)| format!("{n}={v}")).collect();
        let url = format!("http://{}{path}?{}", self.blob, q.join("&"));
        let length = body.len().to_string();
        ms.push(("Content-Length", &length));
        self.send(
            url.trim_end_matches('?'),
            method,
            &ms,
            &self.signature(&signed),
            body,
        )
    }

    fn table(&self, method: &str, path: &str, body: &[u8]) -> u16 {
        let path = format!("/{ACCOUNT}/{path}");
        let date = now();
        let signed = sign::table_string_to_sign(method, &date, ACCOUNT, &path, None);
        // (the content type is the third line, which the crate's requests leave empty)
        let signed = signed.replacen(
            &format!("{method}\n\n\n"),
            &format!("{method}\n\napplication/json\n"),
            1,
        );
        let headers = [
            ("x-ms-date", date.as_str()),
            ("x-ms-version", TABLE_API_VERSION),
            ("Content-Type", "application/json"),
            ("Accept", "application/json;odata=nometadata"),
            ("If-Match", "*"),
        ];
        let headers = if method == "DELETE" {
            &headers[..]
        } else {
            &headers[..4]
        };
        self.send(
            &format!("http://{}{path}", self.table),
            method,
            headers,
            &self.signature(&signed),
            body,
        )
    }

    fn fetch(&self, function: &str, args: Vec<Arg>) -> RemoteRows {
        let key = AccountKey::new(&self.key).unwrap();
        let c = AzStorageConnector::new(
            Arc::new(move |_: &str| Ok(Credential::Key(key.clone()))),
            Settings::from_env().unwrap(),
        );
        let mut s = c.open(function, &args).unwrap();
        s.fetch(&RemoteQuery::default(), 100_000).unwrap()
    }
}

fn text(v: &RemoteValue) -> &str {
    match v {
        RemoteValue::Text(t) => t,
        other => panic!("not text: {other:?}"),
    }
}

fn at(rows: &RemoteRows, name: &str) -> usize {
    rows.columns.iter().position(|c| c.name == name).unwrap()
}

fn nested(rows: &RemoteRows, name: &str) -> RemoteRows {
    let row = rows
        .rows
        .iter()
        .find(|r| text(&r[at(rows, "Name")]) == name)
        .unwrap();
    match &row[at(rows, "Data")] {
        RemoteValue::Rows(l) => l.0.rows(100_000).unwrap(),
        other => panic!("not a table: {other:?}"),
    }
}

#[test]
fn blobs_of_a_real_service_are_listed_and_read() {
    let Some(srv) = real() else { return };
    let container = [("restype", "container")];
    srv.blob("DELETE", CONTAINER, &container, b"");
    assert_eq!(srv.blob("PUT", CONTAINER, &container, b""), 201);
    for name in NAMES {
        let status = srv.blob("PUT", &format!("{CONTAINER}/{name}"), &[], name.as_bytes());
        assert_eq!(status, 201, "{name}");
    }
    let account = format!("http://{}/{ACCOUNT}", srv.blob);
    let containers = srv.fetch("AzureStorage.Blobs", vec![Arg::Text(account)]);
    let blobs = nested(&containers, CONTAINER);
    let mut names: Vec<&str> = blobs.rows.iter().map(|r| text(&r[at(&blobs, "Name")])).collect();
    names.sort_unstable();
    let mut wanted = NAMES;
    wanted.sort_unstable();
    assert_eq!(names, wanted);
    for row in &blobs.rows {
        let name = text(&row[at(&blobs, "Name")]);
        let RemoteValue::Content(c) = &row[at(&blobs, "Content")] else {
            panic!("{row:?}")
        };
        assert_eq!(c.0.read(1 << 20).unwrap(), name.as_bytes(), "{name}");
        for date in ["Date modified", "Date created"] {
            assert!(
                matches!(row[at(&blobs, date)], RemoteValue::DateTime { year: 2026.., .. }),
                "{date}: {row:?}"
            );
        }
    }
    srv.blob("DELETE", CONTAINER, &container, b"");
}

#[test]
fn entities_of_a_real_service_are_read_page_by_page_and_typed() {
    let Some(srv) = real() else { return };
    srv.table("DELETE", &format!("Tables('{TABLE}')"), b"");
    let made = json!({ "TableName": TABLE }).to_string();
    assert!(srv.table("POST", "Tables", made.as_bytes()) < 300);
    for i in 0..ENTITIES {
        let e = json!({"PartitionKey": format!("p{}", i % 3), "RowKey": format!("{i:05}"), "n": i,
            "big": (9_007_199_254_740_993_i64 + i as i64).to_string(), "big@odata.type": "Edm.Int64",
            "price": i as f64 / 8.0 + 0.0625, "paid": i % 2 == 0, "name": "Zoë & co",
            "at": "2026-02-03T04:05:06.789Z", "at@odata.type": "Edm.DateTime"});
        assert!(srv.table("POST", TABLE, e.to_string().as_bytes()) < 300);
    }
    let account = format!("http://{}/{ACCOUNT}", srv.table);
    let tables = srv.fetch("AzureStorage.Tables", vec![Arg::Text(account)]);
    let rows = nested(&tables, TABLE);
    let (key, content) = (at(&rows, "RowKey"), at(&rows, "Content"));
    assert_eq!(rows.rows.len(), ENTITIES);
    for row in &rows.rows {
        let i: i64 = text(&row[key]).parse().unwrap();
        let RemoteValue::Record(fields) = &row[content] else {
            panic!("{row:?}")
        };
        let field = |n: &str| &fields.iter().find(|(f, _)| f == n).unwrap().1;
        assert!(
            matches!(field("big"), RemoteValue::Int(b) if *b == 9_007_199_254_740_993 + i),
            "{fields:?}"
        );
        assert!(
            matches!(field("price"), RemoteValue::Double(p) if *p == i as f64 / 8.0 + 0.0625),
            "{fields:?}"
        );
        assert!(
            matches!(field("paid"), RemoteValue::Logical(b) if *b == (i % 2 == 0)),
            "{fields:?}"
        );
        assert_eq!(text(field("name")), "Zoë & co");
        assert!(
            matches!(
                field("at"),
                RemoteValue::DateTime {
                    year: 2026,
                    month: 2,
                    day: 3,
                    ..
                }
            ),
            "{fields:?}"
        );
    }
    srv.table("DELETE", &format!("Tables('{TABLE}')"), b"");
}
