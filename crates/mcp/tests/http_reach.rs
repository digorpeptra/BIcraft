//! Where a server's connectors go (docs/server/server-mode.md, "Where the connectors connect"): the network
//! the operator allows, never the machine that serves nor its link, whatever name, redirect or
//! protocol leads there. A process has one such rule, so these tests are a binary of their own.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use crate::tempdir::TempDir;
use bicraft_auth::tokens::{self, entry_json};
use bicraft_auth::{Access, AuthConfig, Authenticator, Grant};
use bicraft_mcp::http::HTTP_PROTOCOL_VERSION;
use bicraft_mcp::{HttpConfig, HttpServer};
use serde_json::{Value, json};

#[path = "../../../testsupport/proxy.rs"]
mod proxy;

/// The time a server gives a command where the test is about that time, and elsewhere, where a machine
/// under load may take seconds over a first request.
const MOST: Duration = Duration::from_secs(4);
const AMPLE: Duration = Duration::from_secs(60);

/// Workspaces `a` (its editor's token is returned) and `b`, which only `boss` may open, whom an auth
/// proxy on this machine names in a header.
fn server(name: &str, near: Vec<SocketAddr>, most: Duration) -> (TempDir, HttpServer, String) {
    let dir = TempDir::new(name);
    for ws in ["a", "b"] {
        std::fs::create_dir_all(dir.path().join(ws)).unwrap();
    }
    std::fs::write(dir.path().join("b").join("payroll.txt"), "salaries of b").unwrap();
    let token = tokens::generate().unwrap();
    let mut c = AuthConfig::default();
    let entry = entry_json("ed", &tokens::hash_token(&token).unwrap(), &[], &[]);
    c.add_tokens(tokens::parse(&json!([entry])).unwrap()).unwrap();
    c.merge_json(
        &json!({"proxy": {"trusted": ["127.0.0.1/32", "::1/128"]}}),
        std::path::Path::new("."),
    )
    .unwrap();
    for g in ["token:ed=a", "user:boss=b"] {
        c.acl
            .grants
            .push(Grant::parse_text_as(g, Access::Editor).unwrap());
    }
    let config = HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        allow_network: true,
        connect_near: near,
        max_command_time: most,
        ..HttpConfig::default()
    };
    let server = HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config).unwrap();
    (dir, server, token)
}

/// The answer to `query.preview` of `expression` in workspace `a`, its connectors allowed.
fn preview(a: SocketAddr, token: &str, expression: &str) -> Value {
    let args = json!({"command": "query.preview", "params": {"expression": expression, "scalar": true,
        "allow_connectors": ["web", "postgresql", "sqlserver", "clickhouse"], "timeout_ms": 20000}});
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "run_command", "arguments": args, "_meta": {
            "io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(
        s,
        "POST /w/a/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n\
         Accept: application/json\r\nMCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\n\
         Mcp-Method: tools/call\r\nMcp-Name: run_command\r\nAuthorization: Bearer {token}\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    let (_, json) = out.split_once("\r\n\r\n").unwrap();
    serde_json::from_str::<Value>(json).unwrap()["result"].clone()
}

/// A site on this machine that answers `answer` to everything, and the connections it got.
fn site(answer: String) -> (SocketAddr, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&hits);
    std::thread::spawn(move || {
        for c in l.incoming() {
            let Ok(mut c) = c else { continue };
            count.fetch_add(1, Ordering::SeqCst);
            let _ = c.set_read_timeout(Some(Duration::from_millis(500)));
            let mut buf = [0u8; 4096];
            let _ = c.read(&mut buf);
            let _ = c.write_all(answer.as_bytes());
        }
    });
    (at, hits)
}

fn ok_answer(text: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    )
}

/// Runs the test `name` of this file again in a process of its own whose environment has `variables`,
/// and checks that it was found there and passed.
fn with_credentials(variables: &[&str], name: &str) {
    let given: Vec<(&str, &str)> = variables.iter().map(|n| (*n, "synthetic")).collect();
    with_variables(&given, name);
}

/// The same with the values of `variables`.
fn with_variables(variables: &[(&str, &str)], name: &str) {
    let (_, module) = module_path!().split_once("::").unwrap();
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("{module}::{name}")])
        .envs(variables.iter().copied())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success() && said.contains("1 passed"), "{said}");
}

/// The proxy's identity header is believed from this machine: a query of one workspace's editor that
/// could reach the server itself would be anyone, on any workspace.
#[test]
fn an_editors_query_cannot_pass_for_the_proxy() {
    let (_dir, server, token) = server("reach-self", Vec::new(), AMPLE);
    let a = server.addr();
    let port = a.port();
    for host in ["127.0.0.1", "localhost", "[::ffff:127.0.0.1]", "0.0.0.0"] {
        let m = format!(
            "Text.FromBinary(Web.Contents(\"http://{host}:{port}/w/b/files/payroll.txt\", \
             [Headers=[#\"X-Forwarded-User\"=\"boss\"]]))"
        );
        let r = preview(a, &token, &m);
        assert!(!r.to_string().contains("salaries"), "{host}: {r}");
        assert_eq!(r["isError"], true, "{host}: {r}");
    }
}

/// A source that never answers, or a byte at a time, holds the workspace no longer than a command may
/// run, whatever time the query asked for.
#[test]
fn a_source_that_never_answers_holds_nothing() {
    let names = ["BICRAFT_POSTGRESQL_USER", "BICRAFT_POSTGRESQL_PASSWORD"];
    if names.iter().any(|n| std::env::var_os(n).is_none()) {
        return with_credentials(&names, "a_source_that_never_answers_holds_nothing");
    }
    let slow = |start: &'static [u8], drip: bool| {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { continue };
                std::thread::spawn(move || {
                    let _ = c.write_all(start);
                    while !drip || c.write_all(b"x").is_ok() {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                });
            }
        });
        at
    };
    let silent = slow(b"", false);
    let drips = slow(b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\n", true);
    // each on a server of its own, side by side: every one waits its whole time
    std::thread::scope(|s| {
        for m in [
            format!("Text.FromBinary(Web.Contents(\"http://{silent}/\"))"),
            format!("Text.FromBinary(Web.Contents(\"http://{drips}/\"))"),
            format!("PostgreSQL.Database(\"{silent}\", \"d\")"),
        ] {
            s.spawn(move || {
                let (_dir, server, token) = server("reach-slow", vec![silent, drips], MOST);
                let started = std::time::Instant::now();
                let r = preview(server.addr(), &token, &m);
                let took = started.elapsed();
                assert_eq!(r["isError"], true, "{m}: {r}");
                assert!(r.to_string().contains("--max-command-time"), "{m}: {r}");
                assert!(took < MOST + Duration::from_secs(5), "{m}: {took:?}");
            });
        }
    });
}

/// Neither its other ports nor its link, whichever connector asks, and the refusal says who can
/// allow it; what the operator names is reached, and no further by a redirect from there.
#[test]
fn connectors_keep_off_the_machine_that_serves() {
    // the databases' connectors dial with credentials only, which a server takes from its environment
    let names = [
        "BICRAFT_POSTGRESQL_USER",
        "BICRAFT_POSTGRESQL_PASSWORD",
        "BICRAFT_SQLSERVER_USER",
        "BICRAFT_SQLSERVER_PASSWORD",
        "BICRAFT_CLICKHOUSE_USER",
        "BICRAFT_CLICKHOUSE_PASSWORD",
    ];
    if names.iter().any(|n| std::env::var_os(n).is_none()) {
        return with_credentials(&names, "connectors_keep_off_the_machine_that_serves");
    }
    let (hidden, hits) = site(ok_answer("cloud-key"));
    let (named, _) = site(ok_answer("open-data"));
    let (turns, _) = site(format!(
        "HTTP/1.1 302 Found\r\nLocation: http://{hidden}/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    ));
    let (_dir, server, token) = server("reach-near", vec![named, turns], AMPLE);
    let a = server.addr();
    let web = |url: String| format!("Text.FromBinary(Web.Contents(\"{url}\"))");
    let port = hidden.port();
    for m in [
        web(format!("http://{hidden}/")),
        web(format!("http://{turns}/")),
        web("http://169.254.169.254/latest/meta-data/".into()),
        web("http://[fe80::1]/".into()),
        format!("PostgreSQL.Database(\"127.0.0.1:{port}\", \"d\")"),
        format!("Sql.Database(\"127.0.0.1,{port}\", \"d\")"),
        "Sql.Database(\"127.0.0.1\\named\", \"d\")".to_string(),
        format!("ClickHouse.Database(\"127.0.0.1\", {port}, \"d\"){{0}}[Data]"),
    ] {
        let r = preview(a, &token, &m);
        assert_eq!(r["isError"], true, "{m}: {r}");
        let text = r.to_string();
        assert!(text.contains("--connect-near"), "{m}: {text}");
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "a refused address got a connection"
    );
    let r = preview(a, &token, &web(format!("http://{named}/")));
    assert!(r.to_string().contains("open-data"), "{r}");
}

/// What the test below reads in its child: where the site behind the proxy is, and whether the operator
/// lets the proxy find the names.
const SITE: &str = "BICRAFT_TEST_PROXIED_SITE";
const RESOLVES: &str = "BICRAFT_TEST_PROXY_RESOLVES";

/// A proxy would open what the rule closes: it is never asked for the machine's link, the metadata services
/// nor a name the server cannot check, unless its operator says it refuses them itself; and it is given the
/// address that was checked, which it cannot look up again.
#[test]
fn a_proxy_opens_nothing_the_rule_closes() {
    let web = |url: &str| format!("Text.FromBinary(Web.Contents(\"{url}\"))");
    let Ok(port) = std::env::var(SITE) else {
        let (site, _) = site(ok_answer("open-data"));
        let port = site.port().to_string();
        for resolves in ["no", "yes"] {
            let proxy = proxy::Proxy::start(None);
            let url = proxy.url();
            let given = [
                ("BICRAFT_PROXY", url.as_str()),
                (SITE, &port),
                (RESOLVES, resolves),
            ];
            with_variables(&given, "a_proxy_opens_nothing_the_rule_closes");
            let mut asked = vec![format!("CONNECT 192.0.2.7:{port} HTTP/1.1")];
            if resolves == "yes" {
                asked = vec![
                    format!("GET http://192.0.2.7:{port}/ HTTP/1.1"),
                    format!("GET http://data.example.test:{port}/ HTTP/1.1"),
                ];
            }
            assert_eq!(proxy.seen(), asked, "{resolves}");
        }
        return;
    };
    let resolves = std::env::var(RESOLVES).as_deref() == Ok("yes");
    if resolves {
        let mut set = bicraft_env::proxy::Settings::from_vars(|n| std::env::var(n).ok()).unwrap();
        set.resolves = true;
        bicraft_env::proxy::set(Some(set));
    }
    let (_dir, server, token) = server("reach-proxy", Vec::new(), AMPLE);
    let a = server.addr();
    for host in [
        "127.0.0.1",
        "169.254.169.254",
        "[::ffff:169.254.169.254]",
        "2852039166",
        "168.63.129.16",
        "[fe80::1]",
        "metadata.google.internal",
    ] {
        for scheme in ["http", "https"] {
            let r = preview(a, &token, &web(&format!("{scheme}://{host}:{port}/")));
            assert_eq!(r["isError"], true, "{scheme} {host}: {r}");
            assert!(!r.to_string().contains("open-data"), "{scheme} {host}: {r}");
        }
    }
    let far = preview(a, &token, &web(&format!("http://192.0.2.7:{port}/"))).to_string();
    assert!(far.contains("open-data"), "{far}");
    let named = preview(a, &token, &web(&format!("http://data.example.test:{port}/"))).to_string();
    let what = if resolves { "open-data" } else { "--proxy-resolves" };
    assert!(named.contains(what), "{named}");
}
