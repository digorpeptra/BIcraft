//! Who may do what, as one table (docs/dev/threat-model.md, "Who may do what"): each route of a
//! workspace and each command of the engine, asked by every kind of caller a server knows.

use super::embed::{ask_token, embed_view};
use super::*;

const CONTROL: &str = "control-token-of-the-table-0123456789abcdef";
/// The callers, in the order of the table's columns.
const CALLERS: [&str; 10] = [
    "nobody",
    "a wrong token",
    "a reader of another workspace",
    "a frame",
    "a reader",
    "a reader under model roles",
    "a reader's cookie",
    "an editor",
    "an owner",
    "an owner's cookie",
];

/// One caller: its credential's header lines, and the page it has open (`None`: it can open none, and
/// asks about the reader's).
struct Who {
    auth: String,
    page: Option<Page>,
}

/// A workspace `a` with `roles.pbip` saved, and [`CALLERS`] with a page each.
fn table_server(name: &str) -> (TempDir, HttpServer, String, Vec<Who>) {
    let names = ["ed", "re", "rr", "ow", "ot"];
    let t: Vec<String> = names.iter().map(|_| tokens::generate().unwrap()).collect();
    let mut c = AuthConfig::default();
    let entries: Vec<Value> = names
        .iter()
        .zip(&t)
        .map(|(n, token)| entry_json(n, &tokens::hash_token(token).unwrap(), &[], &[]))
        .collect();
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    c.merge_json(
        &json!({"acl": [
            {"subject": "token:ed", "workspaces": ["a"], "access": "editor"},
            {"subject": "token:re", "workspaces": ["a"], "access": "reader"},
            {"subject": "token:rr", "workspaces": ["a"], "access": "reader", "model_roles": ["East"]},
            {"subject": "token:ow", "workspaces": ["a"], "access": "owner"},
            {"subject": "token:ot", "workspaces": ["b"], "access": "reader"},
        ]}),
        std::path::Path::new("."),
    )
    .unwrap();
    c.embed_key =
        Some(bicraft_auth::embed::EmbedKey::new(b"a secret of the table, long enough to sign").unwrap());
    let dir = workspace(name);
    std::fs::create_dir_all(dir.path().join("b")).unwrap();
    let config = HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        viewer_control: Some(bicraft_mcp::ControlToken::new(CONTROL).unwrap()),
        ..HttpConfig::default()
    };
    let server = start(&dir, config);
    let a = server.addr();
    let [ed, re, rr, ow, ot] = [0, 1, 2, 3, 4].map(|i| bearer(&t[i]));
    roles_shop(a, &t[0]);
    let frame = ask_token(a, &ow, &json!({"file": "roles.pbip"})).json()["token"]
        .as_str()
        .unwrap()
        .to_string();
    let open = |auth: String| {
        let page = Some(page(a, &auth));
        Who { auth, page }
    };
    let (rc, oc) = (login_cookie(a, &re), login_cookie(a, &ow));
    let who = vec![
        Who {
            auth: String::new(),
            page: None,
        },
        Who {
            auth: bearer(&tokens::generate().unwrap()),
            page: None,
        },
        Who { auth: ot, page: None },
        Who {
            auth: bearer(&frame),
            page: Some(embed_view(a, &frame)),
        },
        open(re),
        open(rr),
        open(rc),
        open(ed),
        open(ow),
        open(oc),
    ];
    assert_eq!(who.len(), CALLERS.len());
    let editor = t[0].clone();
    (dir, server, editor, who)
}

/// The status of a request; an answer that goes on (an event stream) is not waited for.
fn status(a: SocketAddr, method: &str, path: &str, headers: &str, body: &str) -> u16 {
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut line = Vec::new();
    let mut byte = [0u8; 1];
    while !line.ends_with(b"\r\n") && matches!(s.read(&mut byte), Ok(1)) {
        line.push(byte[0]);
    }
    let line = String::from_utf8_lossy(&line).into_owned();
    line.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0)
}

/// What a request carries besides its credential.
#[derive(Clone, Copy, PartialEq)]
enum With {
    Nothing,
    /// The page's token and a browser's same-origin headers.
    Page,
    /// The control channel's token, as an agent sends it.
    Control,
}

/// The routes under `/w/a/`, and what each of [`CALLERS`] is answered. `{v}` is the caller's own view.
#[rustfmt::skip]
const ROUTES: &[(&str, &str, With, &str, [u16; 10])] = &[
    ("GET", "view/?ui=html", With::Nothing, "", [401, 401, 404, 403, 200, 200, 200, 200, 200, 200]),
    ("GET", "view/app/no-such-file", With::Nothing, "", [401, 401, 404, 403, 404, 404, 404, 404, 404, 404]),
    ("GET", "view/embed/no-such-file", With::Nothing, "", [404, 404, 404, 404, 404, 404, 404, 404, 404, 404]),
    ("POST", "view/login", With::Nothing, "", [401, 401, 404, 401, 200, 200, 401, 200, 200, 401]),
    // (a login link is its own credential, once)
    ("GET", "view/login/ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff", With::Nothing, "", [404, 404, 404, 404, 404, 404, 404, 404, 404, 404]),
    ("POST", "view/api/session", With::Nothing, "", [401, 401, 404, 200, 200, 200, 401, 200, 200, 401]),
    ("POST", "view/api/session", With::Nothing, r#"{"file": "roles.pbip"}"#, [401, 401, 404, 200, 200, 200, 401, 200, 200, 401]),
    ("POST", "view/api/session", With::Nothing, r#"{"file": "model.bim"}"#, [401, 401, 404, 403, 200, 200, 401, 200, 200, 401]),
    ("GET", "view/api/state?v={v}", With::Nothing, "", [401, 401, 404, 200, 200, 200, 200, 200, 200, 200]),
    ("GET", "view/api/events?v={v}", With::Nothing, "", [401, 401, 404, 200, 200, 200, 200, 200, 200, 200]),
    ("GET", "view/api/contrast/0?v={v}", With::Nothing, "", [401, 401, 404, 200, 200, 200, 200, 200, 200, 200]),
    ("GET", "view/api/drawn/0?v={v}", With::Nothing, "", [401, 401, 404, 200, 200, 200, 200, 200, 200, 200]),
    ("POST", "view/api/interact?v={v}", With::Page, r#"{"action": "reset"}"#, [401, 401, 404, 200, 200, 200, 200, 200, 200, 200]),
    ("POST", "view/api/interact?v={v}", With::Nothing, r#"{"action": "reset"}"#, [401, 401, 404, 403, 403, 403, 403, 403, 403, 403]),
    ("POST", "view/api/interact?v={v}", With::Page, r#"{"action": "export_pdf"}"#, [401, 401, 404, 403, 200, 200, 200, 200, 200, 200]),
    ("GET", "view/api/control", With::Control, "", [401, 401, 404, 403, 403, 403, 401, 200, 200, 401]),
    ("GET", "view/api/control", With::Nothing, "", [401, 401, 404, 403, 403, 403, 401, 401, 401, 401]),
    ("POST", "view/api/control", With::Control, r#"{"method": "ui.inspect"}"#, [401, 401, 404, 403, 403, 403, 401, 503, 503, 401]),
    ("GET", "view/api/control/events?v={v}", With::Nothing, "", [401, 401, 404, 403, 200, 200, 200, 200, 200, 200]),
    ("POST", "view/api/control/reply?v={v}", With::Page, r#"{"seq": 1, "reply": {}}"#, [401, 401, 404, 403, 404, 404, 404, 404, 404, 404]),
    ("GET", "view/embed-tokens", With::Nothing, "", [401, 401, 404, 403, 403, 403, 401, 403, 200, 401]),
    ("GET", "view/embed-tokens?v={v}", With::Page, "", [401, 401, 404, 403, 403, 403, 403, 403, 200, 200]),
    ("POST", "view/embed-token", With::Nothing, r#"{"file": "roles.pbip"}"#, [401, 401, 404, 403, 403, 403, 401, 403, 200, 401]),
    ("POST", "view/embed-token?v={v}", With::Page, r#"{"file": "roles.pbip"}"#, [401, 401, 404, 403, 403, 403, 403, 403, 200, 200]),
    ("POST", "view/embed-revoke", With::Nothing, r#"{"id": "0123456789abcdef0123456789abcdef"}"#, [401, 401, 404, 403, 403, 403, 401, 403, 200, 401]),
    ("POST", "view/embed-revoke?v={v}", With::Page, r#"{"id": "0123456789abcdef0123456789abcdef"}"#, [401, 401, 404, 403, 403, 403, 403, 403, 200, 200]),
    ("GET", "files/", With::Nothing, "", [401, 401, 404, 401, 200, 403, 200, 200, 200, 200]),
    ("GET", "files/model.bim", With::Nothing, "", [401, 401, 404, 401, 200, 403, 200, 200, 200, 200]),
    ("HEAD", "files/model.bim", With::Nothing, "", [401, 401, 404, 401, 200, 403, 200, 200, 200, 200]),
    ("PUT", "files/up.txt", With::Nothing, "x", [401, 401, 404, 401, 403, 403, 401, 201, 412, 401]),
    ("POST", "files/", With::Nothing, "not a zip", [401, 401, 404, 401, 403, 403, 401, 415, 415, 401]),
    ("DELETE", "files/up.txt", With::Nothing, "", [401, 401, 404, 401, 403, 403, 401, 204, 404, 401]),
    ("GET", "mcp", With::Nothing, "", [401, 401, 404, 401, 405, 405, 401, 405, 405, 401]),
    ("GET", "view/api/asset/ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff?v={v}", With::Nothing, "", [401, 401, 404, 404, 404, 404, 404, 404, 404, 404]),
    ("GET", "view/api/download/ffffffffffffffffffffffffffffffff?v={v}", With::Nothing, "", [401, 401, 404, 403, 403, 403, 403, 403, 403, 403]),
    ("GET", "view/api/download/ffffffffffffffffffffffffffffffff?v={v}", With::Page, "", [401, 401, 404, 404, 404, 404, 404, 404, 404, 404]),
    ("POST", "view/api/close?v={v}", With::Nothing, "", [401, 401, 404, 403, 403, 403, 403, 403, 403, 403]),
    ("POST", "view/api/logout?v={v}", With::Nothing, r#"{"all": true}"#, [401, 401, 404, 403, 403, 403, 403, 403, 403, 403]),
    // last: the owner ends every login, its own cookie's too
    ("POST", "view/api/logout?v={v}", With::Page, r#"{"all": true}"#, [401, 401, 404, 403, 403, 403, 403, 403, 200, 401]),
];

#[test]
fn every_route_answers_each_caller_as_the_table_says() {
    let (_dir, server, _, who) = table_server("table-routes");
    let a = server.addr();
    let reader = who[4].page.as_ref().unwrap();
    // a page is its identity's (a cookie's is the identity that logged in), whatever the others may do
    for (i, w) in who.iter().enumerate() {
        for (j, other) in who.iter().enumerate() {
            let (true, Some(p)) = (w.page.is_some(), &other.page) else {
                continue;
            };
            let person = |k: usize| CALLERS[k].trim_end_matches("'s cookie");
            let expected = if person(i) == person(j) { 200 } else { 404 };
            let got = status(a, "GET", &format!("/w/a/view/api/state?v={}", p.vid), &w.auth, "");
            assert_eq!(
                got, expected,
                "{} asks for the page of {}",
                CALLERS[i], CALLERS[j]
            );
        }
    }
    let mut wrong = Vec::new();
    for (method, path, with, body, expected) in ROUTES {
        let got: Vec<u16> = who
            .iter()
            .map(|w| {
                let p = w.page.as_ref().unwrap_or(reader);
                let mut headers = w.auth.clone();
                match with {
                    With::Nothing => {}
                    With::Page => headers.push_str(&format!(
                        "Origin: http://127.0.0.1\r\nSec-Fetch-Site: same-origin\r\nX-Bicraft-Token: {}\r\n",
                        p.token
                    )),
                    With::Control => headers.push_str(&format!("X-Bicraft-Control: {CONTROL}\r\n")),
                }
                if body.starts_with('{') {
                    headers.push_str("Content-Type: application/json\r\n");
                }
                status(
                    a,
                    method,
                    &format!("/w/a/{}", path.replace("{v}", &p.vid)),
                    &headers,
                    body,
                )
            })
            .collect();
        if got != expected {
            wrong.push(format!("(\"{method}\", \"{path}\", {body}, {got:?})"));
        }
    }
    assert!(wrong.is_empty(), "{CALLERS:?}\n{}", wrong.join("\n"));
}

/// The commands a reader under model roles runs: the ones that read data through the roles.
const UNDER_ROLES: [&str; 6] = [
    "file.open",
    "dax.evaluate",
    "table.rows",
    "visual.records",
    "visual.rows",
    "visual.export_data",
];
/// Read-only commands that are not a reader's: they tell what the session's editors do.
const EDITORS: [&str; 3] = ["edit.history", "recovery.list", "view.interactions"];

/// Every command, asked over MCP: a reader is refused what is not a reader's and a reader under
/// model roles all but what applies them, before anything runs; the lists of commands say the same.
#[test]
fn every_command_is_refused_to_the_callers_it_is_not_for() {
    let (dir, server, editor, who) = table_server("table-commands");
    let a = server.addr();
    let revision = || run(a, &editor, "session.revision", json!({}));
    let (before, wrote) = (revision(), files(&dir));
    let ask = |auth: &str, id: &str| {
        let r = call_as(a, auth, "run_command", json!({"command": id, "params": {}}));
        (r["isError"] == true, r["structuredContent"]["error"].to_string())
    };
    let listed = |auth: &str| -> Vec<String> {
        let r = call_as(a, auth, "list_commands", json!({}));
        r["structuredContent"]["commands"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["id"].as_str().unwrap().to_string())
            .collect()
    };
    let (reader, roled) = (&who[4].auth, &who[5].auth);
    let shown = listed(reader);
    let mut asked = 0;
    for c in bicraft_engine::list_commands(None) {
        let policy = bicraft_engine::server_policy(c.id).unwrap();
        let served = !matches!(policy.access, bicraft_engine::Access::Denied(_));
        let open = served && policy.effect.readable() && !EDITORS.contains(&c.id);
        assert_eq!(shown.iter().any(|s| s == c.id), open, "list_commands: {}", c.id);
        if !open {
            let (refused, why) = ask(reader, c.id);
            let said = !served || why.contains("not available to a reader");
            assert!(refused && said, "{}: {why}", c.id);
            asked += 1;
        }
        if !UNDER_ROLES.contains(&c.id) {
            let (refused, why) = ask(roled, c.id);
            assert!(refused && why.contains("model roles apply"), "{}: {why}", c.id);
        }
    }
    assert!(asked > shown.len(), "most commands change something");
    assert_eq!(revision(), before, "a refused command ran");
    assert_eq!(files(&dir), wrote, "a refused command wrote");
}
