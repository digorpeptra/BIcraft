//! Embedding a report in another site (docs/server/embedding.md): the embed page framed only by the
//! operator's origins, embed tokens issued by an owner and refused when tampered, expired, for
//! another workspace or file, or not reader-scoped, and an embed token's reader kept to its
//! report's view, under the token's model roles.

use super::*;
use bicraft_auth::embed::{self, EmbedKey, EmbedRequest};

const SECRET: &[u8] = b"an embed secret of the tests, long enough to sign";
const FRAMER: &str = "https://intranet.example.com";

fn key() -> EmbedKey {
    EmbedKey::new(SECRET).unwrap()
}

/// The roles server of [`roles_config`]'s shape with an owner, embedding on (or off).
pub(super) fn embed_config(t: &Tokens, owner: &str, embedding: bool) -> HttpConfig {
    let mut c = AuthConfig::default();
    let entries: Vec<Value> = [("ed", &t.editor), ("re", &t.reader), ("ow", &owner.to_string())]
        .iter()
        .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
        .collect();
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    c.merge_json(
        &json!({"acl": [
            {"subject": "token:ow", "workspaces": ["a"], "access": "owner"},
            {"subject": "token:ed", "workspaces": ["a"], "access": "editor"},
            {"subject": "token:re", "workspaces": ["a"], "access": "reader"},
        ]}),
        std::path::Path::new("."),
    )
    .unwrap();
    if embedding {
        c.embed_origins = vec![FRAMER.to_string()];
        c.embed_key = Some(key());
    }
    HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        ..HttpConfig::default()
    }
}

fn csp(r: &Response) -> String {
    r.header("content-security-policy").unwrap_or_default()
}

/// The `frame-ancestors` directive of a policy.
fn ancestors(policy: &str) -> String {
    policy
        .split(';')
        .map(str::trim)
        .find(|d| d.starts_with("frame-ancestors"))
        .unwrap_or_default()
        .to_string()
}

#[test]
fn only_the_embed_page_may_be_framed_and_only_by_the_allowed_origins() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let rd = bearer(&t.reader);

    // embedding off: no embed page, and nothing may be framed
    let dir = workspace("embed-off");
    let server = start(&dir, embed_config(&t, &ow, false));
    let a = server.addr();
    assert_eq!(request(a, "GET", "/w/a/view/embed/", "", b"").status, 404);
    let r = request(a, "GET", "/w/a/view/?ui=html", &rd, b"");
    assert_eq!(ancestors(&csp(&r)), "frame-ancestors 'none'");
    drop(server);

    // embedding on: the embed page names the allowed origin, every other page still 'none'
    let dir = workspace("embed-on");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    // the embed page needs no credentials (its token is in the fragment, read by the app)
    let r = request(a, "GET", "/w/a/view/embed/", "", b"");
    assert!(r.status == 200 || r.status == 404, "{}", r.text());
    assert_eq!(ancestors(&csp(&r)), format!("frame-ancestors {FRAMER}"));
    assert!(!csp(&r).contains('*'), "{}", csp(&r));
    if r.status == 200 {
        assert!(r.text().contains("bicraft_canvas"), "{}", r.text());
    }
    let r = request(a, "GET", "/w/a/view/embed", "", b"");
    assert_eq!(r.status, 308);
    assert_eq!(r.header("location").as_deref(), Some("/w/a/view/embed/"));
    assert_eq!(request(a, "POST", "/w/a/view/embed/", "", b"").status, 405);
    for path in ["/w/a/view/?ui=html", "/w/a/view/app/"] {
        let r = request(a, "GET", path, &rd, b"");
        assert_eq!(ancestors(&csp(&r)), "frame-ancestors 'none'", "{path}");
        assert!(!csp(&r).contains(FRAMER), "{path}");
    }
}

/// `POST /w/a/view/embed-token` as `auth`.
pub(super) fn ask_token(a: SocketAddr, auth: &str, body: &Value) -> Response {
    request(
        a,
        "POST",
        "/w/a/view/embed-token",
        &format!("{auth}Content-Type: application/json\r\n"),
        body.to_string().as_bytes(),
    )
}

/// The document view an embed token opens (`POST api/session` with no body).
pub(super) fn embed_view(a: SocketAddr, token: &str) -> Page {
    let r = session(a, &bearer(token));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = r.json();
    assert_eq!(j["access"], "reader");
    Page {
        vid: j["view"].as_str().unwrap().to_string(),
        token: j["token"].as_str().unwrap().to_string(),
    }
}

fn signed(key: &EmbedKey, file: &str, roles: &[&str], user: Option<&str>) -> String {
    let r = EmbedRequest {
        workspace: "a".into(),
        file: file.into(),
        roles: roles.iter().map(|r| r.to_string()).collect(),
        user: user.map(str::to_string),
        custom_data: None,
        exports: Default::default(),
        lang: None,
        ttl_secs: 600,
    };
    embed::issue(key, &r).unwrap().token
}

/// `CUSTOMDATA()` from an embed token: frames that differ by it alone see their own rows, turn
/// after turn, and a token with another text never takes over a frame's view.
#[test]
fn embed_tokens_carry_custom_data() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-custom-data");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    let card_name = tenant_shop(a, &t.editor);
    let token = |data: Option<&str>| {
        let mut body = json!({"file": "roles.pbip", "model_roles": ["Tenant"]});
        if let Some(d) = data {
            body["custom_data"] = json!(d);
        }
        let r = ask_token(a, &bearer(&ow), &body);
        assert_eq!(r.status, 200, "{}", r.text());
        bearer(r.json()["token"].as_str().unwrap())
    };
    let frames: Vec<(String, Page, Option<f64>)> = [
        (Some("East"), Some(150.0)),
        (Some("West"), Some(12.0)),
        (None, None),
    ]
    .into_iter()
    .map(|(data, total)| {
        let auth = token(data);
        let p = embed_view(a, auth.trim_start_matches("Authorization: Bearer ").trim());
        (auth, p, total)
    })
    .collect();
    for _ in 0..2 {
        for (auth, p, total) in &frames {
            assert_eq!(card(a, auth, p, &card_name).as_f64(), *total);
        }
    }
    let other = request(
        a,
        "GET",
        &format!("/w/a/view/api/state?v={}", frames[0].1.vid),
        &frames[1].0,
        b"",
    );
    assert_eq!(other.status, 404, "{}", other.text());
    for bad in [json!(7), json!(""), json!("x".repeat(2000))] {
        let body = json!({"file": "roles.pbip", "model_roles": ["Tenant"], "custom_data": bad});
        assert_eq!(ask_token(a, &bearer(&ow), &body).status, 400);
    }
}

#[test]
fn embed_tokens_open_their_report_for_a_reader_under_their_roles() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-tokens");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    let card_name = roles_shop(a, &t.editor);

    // an owner issues a token; editors and readers may not; a missing file is refused
    let ask = json!({"file": "roles.pbip", "model_roles": ["East"], "ttl_secs": 600});
    for who in [&t.editor, &t.reader] {
        assert_eq!(ask_token(a, &bearer(who), &ask).status, 403);
    }
    let missing = ask_token(a, &bearer(&ow), &json!({"file": "nope.pbip"}));
    assert_eq!(missing.status, 404, "{}", missing.text());
    let too_long = ask_token(
        a,
        &bearer(&ow),
        &json!({"file": "roles.pbip", "ttl_secs": 999_999}),
    );
    assert_eq!(too_long.status, 400, "{}", too_long.text());
    let r = ask_token(a, &bearer(&ow), &ask);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let east = r.json()["token"].as_str().unwrap().to_string();
    assert!(embed::is_embed_token(&east));

    // the token opens a reader's view of its file, through its roles
    let auth = bearer(&east);
    let p = embed_view(a, &east);
    assert_eq!(card(a, &auth, &p, &card_name), json!(150));
    let r = interact(a, &auth, &p, &json!({"action": "reset"}));
    assert_eq!(r.status, 200, "{}", r.text());
    // a visual's rows past those shown are read from its view, through its roles too; never by a
    // command on the view's MCP endpoint
    let more = json!({"action": "rows", "page": "Main", "visual": card_name, "offset": 0});
    let r = interact(a, &auth, &p, &more);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["result"]["rows"]["data"]["rows"], json!([[150]]));
    let r = request(
        a,
        "POST",
        &format!("/w/a/mcp/view/{}", p.vid),
        &format!("{auth}Content-Type: application/json\r\n"),
        b"{}",
    );
    assert_eq!(r.status, 401, "{}", r.text());
    // its user is USERPRINCIPALNAME()
    let mine = signed(&key(), "roles.pbip", &["Mine"], Some("rme"));
    let pm = embed_view(a, &mine);
    assert_eq!(card(a, &bearer(&mine), &pm, &card_name), json!(107));

    // another file than the token's is refused
    std::fs::copy(
        dir.path().join("a").join("model.bim"),
        dir.path().join("a").join("other.bim"),
    )
    .unwrap();
    let r = request(
        a,
        "POST",
        "/w/a/view/api/session",
        &format!("{auth}Content-Type: application/json\r\n"),
        json!({"file": "other.bim"}).to_string().as_bytes(),
    );
    assert_eq!(r.status, 403, "{}", r.text());

    // nothing but its view's API: no commands, no files, no page, no logout
    let mcp = request(
        a,
        "POST",
        "/w/a/mcp",
        &format!("{auth}Content-Type: application/json\r\n"),
        b"{}",
    );
    assert_eq!(mcp.status, 401, "{}", mcp.text());
    for (method, path) in [
        ("GET", "/w/a/files/"),
        ("GET", "/w/a/files/roles.pbip/"),
        ("GET", "/w/a/view/"),
        ("GET", "/w/a/view/app/"),
        ("POST", "/w/a/view/api/logout"),
        ("POST", "/w/a/view/embed-token"),
        ("POST", "/w/a/view/embed-revoke"),
    ] {
        let r = request(a, method, path, &auth, b"");
        assert!(
            r.status == 401 || r.status == 403,
            "{method} {path}: {} {}",
            r.status,
            r.text()
        );
    }
}

/// A frame is not told where the model's tables are read from: neither by the age of the rows the
/// project keeps nor elsewhere. A reader who signs in is.
#[test]
fn a_frame_is_not_told_the_sources_of_the_projects_rows() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-sources");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    shop(a, &t.editor);
    let source = "hr-payroll.internal.example";
    let m = format!("let Source = OData.Feed(\"https://{source}/odata/\") in Source");
    for (id, p) in [
        (
            "table.add",
            json!({"name": "Pay", "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": "Pay", "name": "Id", "data_type": "string"}),
        ),
        ("file.save", json!({})),
    ] {
        run(a, &t.editor, id, p);
    }
    let auth = bearer(&t.reader);
    let snap = state(a, &auth, &page(a, &auth));
    let told = &snap["model"]["data_state"]["sources"];
    assert!(told.to_string().contains(source), "{told}");
    let token = signed(&key(), "shop.pbip", &[], None);
    let snap = state(a, &bearer(&token), &embed_view(a, &token));
    assert!(snap["model"]["tables"].to_string().contains("Pay"));
    assert!(!snap.to_string().contains(source), "{snap}");
}

/// Every route of the server under a reader's embed token: its view's, and the status anything else
/// answers (docs/server/embedding.md, "What a token reaches"). A route added to the server that a token
/// reaches belongs in the first list, or is a leak.
#[test]
fn an_embed_token_reaches_its_views_routes_and_no_other() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-routes");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    roles_shop(a, &t.editor);
    let token = signed(&key(), "roles.pbip", &["East"], None);
    let auth = bearer(&token);
    let mine = embed_view(a, &token);
    let other = embed_view(a, &signed(&key(), "roles.pbip", &["West"], None));
    let ask = |method: &str, path: &str| {
        let headers = format!("{auth}Content-Type: application/json\r\n");
        request(
            a,
            method,
            path,
            &headers,
            if method == "GET" { b"" } else { b"{}" },
        )
    };

    // its own view; the image named does not exist, and an export asks for the view's token too
    let v = &mine.vid;
    for (path, status) in [
        (format!("state?v={v}"), 200),
        (format!("contrast/0?v={v}"), 200),
        (format!("drawn/0?v={v}"), 200),
        (format!("asset/0123456789abcdef0123456789abcdef?v={v}"), 404),
        (format!("download/0123456789abcdef0123456789abcdef?v={v}"), 403),
    ] {
        let r = ask("GET", &format!("/w/a/view/api/{path}"));
        assert_eq!(r.status, status, "{path}: {}", r.text());
    }
    // another frame's view is no view of its own, whatever is asked of it
    let v = &other.vid;
    for path in ["state", "events", "contrast/0", "drawn/0"] {
        let r = ask("GET", &format!("/w/a/view/api/{path}?v={v}"));
        assert_eq!(r.status, 404, "{path}: {}", r.text());
    }
    let page = json!({"action": "page", "page": "Main"});
    for (path, body) in [("interact", page.to_string()), ("close", String::new())] {
        let headers = format!(
            "{auth}Content-Type: application/json\r\nX-Bicraft-Token: {}\r\n",
            other.token
        );
        let url = format!("/w/a/view/api/{path}?v={v}");
        assert_eq!(
            request(a, "POST", &url, &headers, body.as_bytes()).status,
            404,
            "{path}"
        );
    }

    // nothing else of the workspace, of another one or of the server
    for (method, path) in [
        ("POST", "/w/a/mcp"),
        ("GET", "/w/a/mcp"),
        ("POST", &format!("/w/a/mcp/view/{}", mine.vid)),
        ("GET", "/w/a/files/"),
        ("GET", "/w/a/files/roles.pbip"),
        ("PUT", "/w/a/files/new.pbip"),
        ("DELETE", "/w/a/files/roles.pbip"),
        ("GET", "/w/a/view/"),
        ("GET", "/w/a/view/app/"),
        ("GET", "/w/a/view/login"),
        ("POST", "/w/a/view/login"),
        ("POST", "/w/a/view/api/logout"),
        ("GET", "/w/a/view/api/control"),
        ("POST", "/w/a/view/api/control"),
        ("GET", "/w/a/view/api/control/events"),
        ("POST", "/w/a/view/api/control/reply"),
        ("POST", "/w/a/view/api/open-in-desktop"),
        ("GET", "/w/a/view/embed-tokens"),
        ("POST", "/w/a/view/embed-token"),
        ("POST", "/w/a/view/embed-revoke"),
        ("POST", "/w/b/view/api/session"),
        ("GET", "/w/b/files/"),
        ("GET", "/metrics"),
    ] {
        let r = ask(method, path);
        eprintln!("{method} {path}: {}", r.status);
        assert!(
            (400..500).contains(&r.status),
            "{method} {path}: {} {}",
            r.status,
            r.text()
        );
        assert!(!r.text().contains("roles.pbip"), "{method} {path}: {}", r.text());
    }
    // the view still there after all of it
    assert_eq!(
        ask("GET", &format!("/w/a/view/api/state?v={}", mine.vid)).status,
        200
    );
}

#[test]
fn embed_tokens_are_refused_when_forged_expired_or_out_of_scope() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-refusals");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    roles_shop(a, &t.editor);
    let good = signed(&key(), "roles.pbip", &[], None);
    assert_eq!(session(a, &bearer(&good)).status, 200);

    let now = embed::now_secs();
    let payload = |ws: &str, access: &str, iat: u64, exp: u64| {
        json!({"v": 1, "ws": ws, "file": "roles.pbip", "access": access, "iat": iat, "exp": exp,
               "roles": [], "user": null, "jti": "00"})
    };
    let other_key = EmbedKey::new(b"another secret, as after a rotation of the key").unwrap();
    // a payload changed after signing: the signature no longer matches
    let (p, s) = good.trim_start_matches(embed::PREFIX).split_once('.').unwrap();
    let mut forged = p.as_bytes().to_vec();
    forged[3] = if forged[3] == b'A' { b'B' } else { b'A' };
    let tampered = format!("{}{}.{s}", embed::PREFIX, String::from_utf8(forged).unwrap());
    let cases = [
        ("tampered", tampered, 401),
        (
            "expired",
            embed::sign_payload(&key(), &payload("a", "reader", now - 7200, now - 3600)),
            401,
        ),
        ("another secret", signed(&other_key, "roles.pbip", &[], None), 401),
        (
            "another workspace",
            embed::sign_payload(&key(), &payload("b", "reader", now, now + 600)),
            403,
        ),
        (
            "editor-scoped",
            embed::sign_payload(&key(), &payload("a", "editor", now, now + 600)),
            403,
        ),
    ];
    for (why, token, status) in cases {
        let r = session(a, &bearer(&token));
        assert_eq!(r.status, status, "{why}: {}", r.text());
        // the reason is coarse: never the token, the secret or the payload
        assert!(!r.text().contains(&token), "{why}");
        assert!(!r.text().contains("roles.pbip"), "{why}: {}", r.text());
        if status == 401 {
            assert!(r.header("www-authenticate").is_some(), "{why}");
        }
    }
    // a token of workspace a reaches no other workspace
    let r = request(a, "POST", "/w/b/view/api/session", &bearer(&good), b"");
    assert!(r.status == 403 || r.status == 404, "{}", r.text());

    // a server without embed tokens takes none
    drop(server);
    let dir = workspace("embed-refusals-off");
    let server = start(&dir, embed_config(&t, &ow, false));
    let a = server.addr();
    roles_shop(a, &t.editor);
    assert_eq!(session(a, &bearer(&good)).status, 401);
    assert_eq!(
        ask_token(a, &bearer(&ow), &json!({"file": "roles.pbip"})).status,
        404
    );
}

/// G43: `GET …/view/api/font/<languages>/<characters>` answers a caller of the workspace fonts made
/// for those characters, an embed token's page too, and nobody else; no file is reachable.
#[test]
fn the_browser_app_gets_fonts_for_the_characters_it_lacks() {
    use bicraft_render::{face_server, fallback};
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("viewer-fonts");
    let fonts = TempDir::new("viewer-fonts-dir");
    let font = fallback::stand_in("Yu Gothic UI", &['\u{4e2d}'], 'W').unwrap();
    std::fs::write(fonts.path().join("yu.ttf"), font).unwrap();
    let mut c = embed_config(&t, &ow, true);
    c.faces = Arc::new(face_server::FaceServer::new(
        vec![fonts.path().to_path_buf()],
        false,
    ));
    let server = start(&dir, c);
    let a = server.addr();
    roles_shop(a, &t.editor);
    let get = |auth: &str, path: &str| request(a, "GET", &format!("/w/a/view/api/font/{path}"), auth, b"");
    let r = get(&bearer(&t.reader), "ja-JP/4e2d");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(face_server::decode(&r.body).unwrap().len(), 1);
    let east = ask_token(
        a,
        &bearer(&ow),
        &json!({"file": "roles.pbip", "model_roles": ["East"]}),
    );
    let east = east.json()["token"].as_str().unwrap().to_string();
    assert_eq!(get(&bearer(&east), "ja-JP/4e2d").status, 200);
    assert_eq!(
        get(&bearer(&tokens::generate().unwrap()), "ja-JP/4e2d").status,
        401
    );
    for bad in ["", "-/yu.ttf", "../../roles.pbip/4e2d", "-/%2e%2e%2froles.pbip"] {
        assert_eq!(get(&bearer(&t.reader), bad).status, 400, "{bad}");
    }
}

/// `POST /w/a/view/embed-revoke` as `auth`.
fn revoke(a: SocketAddr, auth: &str, body: &Value) -> Response {
    request(
        a,
        "POST",
        "/w/a/view/embed-revoke",
        &format!("{auth}Content-Type: application/json\r\n"),
        body.to_string().as_bytes(),
    )
}

#[test]
fn an_owner_revokes_an_embed_token_and_its_views_close() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-revoke");
    let keep = TempDir::new("embed-revoke-keep");
    let kept = || HttpConfig {
        logins_dir: Some(keep.path().to_path_buf()),
        ..embed_config(&t, &ow, true)
    };
    let server = start(&dir, kept());
    let a = server.addr();
    roles_shop(a, &t.editor);
    let ask = json!({"file": "roles.pbip", "ttl_secs": 600});
    let issue = || {
        let r = ask_token(a, &bearer(&ow), &ask);
        assert_eq!(r.status, 200, "{}", r.text());
        let j = r.json();
        (
            j["token"].as_str().unwrap().to_string(),
            j["id"].as_str().unwrap().to_string(),
        )
    };
    let (first, first_id) = issue();
    let (second, second_id) = issue();
    let (third, third_id) = issue();
    let p1 = embed_view(a, &first);
    let p2 = embed_view(a, &second);
    state(a, &bearer(&first), &p1);

    // only an owner revokes, with one of the two body shapes
    for who in [&t.editor, &t.reader] {
        assert_eq!(revoke(a, &bearer(who), &json!({"token": first})).status, 403);
    }
    for bad in [
        json!({}),
        json!({"token": first, "id": first_id}),
        json!({"id": "not an id"}),
    ] {
        assert_eq!(revoke(a, &bearer(&ow), &bad).status, 400, "{bad}");
    }
    let r = revoke(a, &bearer(&ow), &json!({"token": first}));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["revoked"], true);
    assert_eq!(r.json()["id"], first_id.as_str());

    // the revoked token is refused, with a reason that names no value
    let r = session(a, &bearer(&first));
    assert_eq!(r.status, 401, "{}", r.text());
    assert!(r.text().contains("revoked"), "{}", r.text());
    assert!(!r.text().contains(&first_id), "{}", r.text());
    assert!(r.header("www-authenticate").is_some());
    // its view closed: not even a token of the same scope finds it
    let gone = request(
        a,
        "GET",
        &format!("/w/a/view/api/state?v={}", p1.vid),
        &bearer(&second),
        b"",
    );
    assert_eq!(gone.status, 404, "{}", gone.text());
    // an unrevoked token keeps its view
    state(a, &bearer(&second), &p2);

    // by its id alone
    let r = revoke(a, &bearer(&ow), &json!({"id": third_id}));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(session(a, &bearer(&third)).status, 401);
    drop(server);

    // kept across a restart, without the tokens themselves
    let text = std::fs::read_to_string(keep.path().join("embed-revoked.json")).unwrap();
    assert!(text.contains(&first_id) && text.contains(&third_id), "{text}");
    assert!(!text.contains(&first), "{text}");
    let server = start(&dir, kept());
    let a = server.addr();
    assert_eq!(session(a, &bearer(&first)).status, 401);
    assert_eq!(session(a, &bearer(&third)).status, 401);
    assert_eq!(session(a, &bearer(&second)).status, 200);
    // the owner still sees the one that holds, and can end it
    let listed = request(a, "GET", "/w/a/view/embed-tokens", &bearer(&ow), b"").json();
    let ids: Vec<&Value> = listed["tokens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| &t["id"])
        .collect();
    assert_eq!(ids, [&json!(second_id)]);
    assert_eq!(listed["tokens"][0]["file"], "roles.pbip");
    let text = std::fs::read_to_string(keep.path().join("embed-issued.json")).unwrap();
    assert!(!text.contains("bce_"), "{text}");
    let r = revoke(a, &bearer(&ow), &json!({"id": second_id}));
    assert_eq!(r.json()["revoked"], true, "{}", r.text());
    assert_eq!(session(a, &bearer(&second)).status, 401);
}

/// Two replicas with one private folder: each lists what the other issued, to an owner only, and a
/// token revoked at one is refused at the other, whose open frame hears it.
#[test]
fn replicas_share_the_issued_and_the_revoked_tokens() {
    use std::io::{Read as _, Write as _};
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let keep = TempDir::new("embed-replicas-keep");
    let kept = || HttpConfig {
        logins_dir: Some(keep.path().to_path_buf()),
        ..embed_config(&t, &ow, true)
    };
    let (dir1, dir2) = (workspace("embed-replica-1"), workspace("embed-replica-2"));
    let (one, two) = (start(&dir1, kept()), start(&dir2, kept()));
    let (one, two) = (one.addr(), two.addr());
    for a in [one, two] {
        roles_shop(a, &t.editor);
    }
    let issue = |a: SocketAddr| {
        let r = ask_token(a, &bearer(&ow), &json!({"file": "roles.pbip", "ttl_secs": 600}));
        assert_eq!(r.status, 200, "{}", r.text());
        let j = r.json();
        (
            j["token"].as_str().unwrap().to_string(),
            j["id"].as_str().unwrap().to_string(),
        )
    };
    let (first, first_id) = issue(one);
    let (second, second_id) = issue(two);
    let ids = |a: SocketAddr| -> Vec<String> {
        let j = listed(a, &bearer(&ow)).json();
        let list = j["tokens"].as_array().unwrap();
        list.iter()
            .map(|t| t["id"].as_str().unwrap().to_string())
            .collect()
    };
    for a in [one, two] {
        assert_eq!(ids(a), [second_id.clone(), first_id.clone()]);
        for (auth, status) in [
            (bearer(&t.editor), 403),
            (bearer(&t.reader), 403),
            (bearer(&first), 403),
            (String::new(), 401),
        ] {
            assert_eq!(listed(a, &auth).status, status);
            assert_ne!(revoke(a, &auth, &json!({"id": first_id})).status, 200);
        }
    }
    // a frame is open on the second replica with the first one's token
    let p = embed_view(two, &first);
    let mut stream = std::net::TcpStream::connect(two).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "GET /w/a/view/api/events?v={} HTTP/1.1\r\nHost: {two}\r\n{}\r\n",
        p.vid,
        bearer(&first)
    )
    .unwrap();
    let r = revoke(one, &bearer(&ow), &json!({"id": first_id}));
    assert_eq!(r.json()["revoked"], true, "{}", r.text());
    // no request says so to the second replica: its stream ends by itself
    let start = std::time::Instant::now();
    let mut buf = [0u8; 4096];
    while stream.read(&mut buf).expect("the stream is silent") > 0 {
        assert!(
            start.elapsed().as_secs() < 20,
            "the stream outlives its revoked token"
        );
    }
    for a in [one, two] {
        let r = session(a, &bearer(&first));
        assert!(r.status == 401 && r.text().contains("revoked"), "{}", r.text());
        assert_eq!(ids(a), std::slice::from_ref(&second_id));
        assert_eq!(session(a, &bearer(&second)).status, 200);
    }
}

/// An open frame hears that its token expired: its event stream ends then, and what it asks next
/// is refused, while a token that still holds keeps its stream.
#[test]
fn an_embed_views_event_stream_ends_when_its_token_expires() {
    use std::io::{Read as _, Write as _};
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-expiry");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    roles_shop(a, &t.editor);
    let token = |life: u64| {
        let now = embed::now_secs();
        embed::sign_payload(
            &key(),
            &json!({"v": 1, "ws": "a", "file": "roles.pbip", "access": "reader", "iat": now,
                    "exp": now + life, "roles": [], "user": null, "jti": format!("life{life}")}),
        )
    };
    let open = |token: &str| {
        let p = embed_view(a, token);
        let mut s = std::net::TcpStream::connect(a).unwrap();
        s.set_read_timeout(Some(std::time::Duration::from_millis(200)))
            .unwrap();
        write!(
            s,
            "GET /w/a/view/api/events?v={} HTTP/1.1\r\nHost: {a}\r\n{}\r\n",
            p.vid,
            bearer(token)
        )
        .unwrap();
        (s, p)
    };
    let start = std::time::Instant::now();
    let (mut lasts, _) = open(&token(600));
    // several times what this machine takes to open a view, so that it opens before its token's end
    let life = 3 + 4 * start.elapsed().as_secs();
    let ends_at = embed::now_secs() + life;
    let short = token(life);
    let (mut ends, p) = open(&short);
    // whether the stream has ended by now
    let ended = |s: &mut std::net::TcpStream| {
        let mut buf = [0u8; 4096];
        loop {
            match s.read(&mut buf) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
    };
    assert!(
        !ended(&mut ends) || embed::now_secs() >= ends_at,
        "ended before its token's expiry"
    );
    let start = std::time::Instant::now();
    while !ended(&mut ends) {
        assert!(start.elapsed().as_secs() < 40, "the stream outlives its token");
    }
    assert!(!ended(&mut lasts), "a valid token's stream ended");
    let r = request(
        a,
        "GET",
        &format!("/w/a/view/api/state?v={}", p.vid),
        &bearer(&short),
        b"",
    );
    assert_eq!(r.status, 401, "{}", r.text());
}

#[test]
fn a_renewed_token_takes_over_its_frames_view() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-renewal");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    let card_name = roles_shop(a, &t.editor);
    let first = signed(&key(), "roles.pbip", &["East"], None);
    let p = embed_view(a, &first);
    assert_eq!(card(a, &bearer(&first), &p, &card_name), json!(150));

    // a token of another scope does not reach the frame's view
    for other in [
        signed(&key(), "roles.pbip", &["West"], None),
        signed(&key(), "roles.pbip", &["East"], Some("rme")),
    ] {
        let r = request(
            a,
            "GET",
            &format!("/w/a/view/api/state?v={}", p.vid),
            &bearer(&other),
            b"",
        );
        assert_eq!(r.status, 404, "{}", r.text());
    }
    // a renewed token of the same scope goes on with the same view and its state
    let renewed = signed(&key(), "roles.pbip", &["East"], None);
    assert_eq!(card(a, &bearer(&renewed), &p, &card_name), json!(150));
    let r = interact(a, &bearer(&renewed), &p, &json!({"action": "reset"}));
    assert_eq!(r.status, 200, "{}", r.text());
}

/// `GET /w/a/view/embed-tokens` as `auth`.
fn listed(a: SocketAddr, auth: &str) -> Response {
    request(a, "GET", "/w/a/view/embed-tokens", auth, b"")
}

/// The owner's list names what this server issued, and only that: no token, user or custom data;
/// an editor, a reader, an embed token and a caller without credentials get none of it.
#[test]
fn an_owner_lists_the_tokens_this_server_issued_and_only_an_owner() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-list");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    roles_shop(a, &t.editor);
    let ow = bearer(&ow);
    let issue = |body: Value| {
        let r = ask_token(a, &ow, &body);
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()
    };
    let first = issue(
        json!({"file": "roles.pbip", "model_roles": ["East"], "ttl_secs": 900,
                             "user": "ana@example.com", "custom_data": "tenant-42"}),
    );
    let second = issue(json!({"file": "roles.pbip"}));
    assert_eq!(first["page"], "http://127.0.0.1/w/a/view/embed/");

    let r = listed(a, &ow);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let j = r.json();
    let tokens = j["tokens"].as_array().unwrap();
    assert_eq!(tokens.len(), 2);
    // newest first
    assert_eq!(tokens[0]["id"], second["id"]);
    assert_eq!(tokens[1]["id"], first["id"]);
    assert_eq!(tokens[1]["file"], "roles.pbip");
    assert_eq!(tokens[1]["model_roles"], json!(["East"]));
    assert_eq!(tokens[1]["expires_at"], first["expires_at"]);
    assert_eq!(j["complete"], true);
    assert_eq!(j["framed_by"], json!([FRAMER]));
    assert_eq!(j["page"], first["page"]);
    for secret in [
        first["token"].as_str().unwrap(),
        second["token"].as_str().unwrap(),
        "ana@example.com",
        "tenant-42",
    ] {
        assert!(!r.text().contains(secret), "{}", r.text());
    }

    // only an owner
    for (who, auth, status) in [
        ("editor", bearer(&t.editor), 403),
        ("reader", bearer(&t.reader), 403),
        ("nobody", String::new(), 401),
        ("embed token", bearer(first["token"].as_str().unwrap()), 403),
    ] {
        let r = listed(a, &auth);
        assert_eq!(r.status, status, "{who}: {}", r.text());
        assert!(!r.text().contains(first["id"].as_str().unwrap()), "{who}");
    }
    assert_eq!(request(a, "POST", "/w/a/view/embed-tokens", &ow, b"").status, 405);

    // a revoked token leaves the list
    let r = revoke(a, &ow, &json!({"id": second["id"]}));
    assert_eq!(r.status, 200, "{}", r.text());
    let j = listed(a, &ow).json();
    assert_eq!(j["tokens"].as_array().unwrap().len(), 1);
    assert_eq!(j["tokens"][0]["id"], first["id"]);

    // the owner's app is told it may offer the screen; no one else's is
    for (auth, offered) in [
        (ow.clone(), true),
        (bearer(&t.editor), false),
        (bearer(&t.reader), false),
    ] {
        let p = page(a, &auth);
        let snap = state(a, &auth, &p);
        assert_eq!(snap["view"]["embed_tokens"] == true, offered, "{}", snap["view"]);
    }

    // without an embed secret there is nothing to list
    drop(server);
    let owner = tokens::generate().unwrap();
    let dir = workspace("embed-list-off");
    let server = start(&dir, embed_config(&t, &owner, false));
    assert_eq!(listed(server.addr(), &bearer(&owner)).status, 404);
}

/// The app's screen signs with its login cookie, only together with its own view and that view's
/// token: a cookie alone, another page's view or a wrong token are refused.
#[test]
fn the_owners_screen_signs_with_its_view_and_that_views_token() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-screen");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    roles_shop(a, &t.editor);
    let cookie = login_cookie(a, &bearer(&ow));
    let p = page(a, &cookie);
    let other = page(a, &bearer(&t.reader));
    let send = |cookie: &str, method: &str, route: &str, vid: &str, token: &str, body: &str| {
        request(
            a,
            method,
            &format!("/w/a/view/{route}?v={vid}"),
            &format!(
                "{cookie}Origin: http://127.0.0.1\r\nSec-Fetch-Site: same-origin\r\n\
                 X-Bicraft-Token: {token}\r\nContent-Type: application/json\r\n"
            ),
            body.as_bytes(),
        )
    };
    let ask = r#"{"file": "roles.pbip", "ttl_secs": 600}"#;
    let r = send(&cookie, "POST", "embed-token", &p.vid, &p.token, ask);
    assert_eq!(r.status, 200, "{}", r.text());
    let id = r.json()["id"].as_str().unwrap().to_string();
    let r = send(&cookie, "GET", "embed-tokens", &p.vid, &p.token, "");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["tokens"][0]["id"], id.as_str());

    // the cookie alone signs none of them
    for (method, route) in [
        ("GET", "embed-tokens"),
        ("POST", "embed-token"),
        ("POST", "embed-revoke"),
    ] {
        let r = request(
            a,
            method,
            &format!("/w/a/view/{route}"),
            &format!("{cookie}Content-Type: application/json\r\n"),
            ask.as_bytes(),
        );
        assert_eq!(r.status, 401, "{method} {route}: {}", r.text());
        // nor a view without its token, or with another page's
        let r = send(&cookie, method, route, &p.vid, &other.token, ask);
        assert_eq!(r.status, 403, "{method} {route}: {}", r.text());
        // nor another identity's view
        let r = send(&cookie, method, route, &other.vid, &other.token, ask);
        assert_eq!(r.status, 404, "{method} {route}: {}", r.text());
        // nor a page of another site
        let r = request(
            a,
            method,
            &format!("/w/a/view/{route}?v={}", p.vid),
            &format!(
                "{cookie}Origin: https://evil.example.com\r\nX-Bicraft-Token: {}\r\n\
                 Content-Type: application/json\r\n",
                p.token
            ),
            ask.as_bytes(),
        );
        assert_eq!(r.status, 403, "{method} {route}: {}", r.text());
    }
    // a reader signed in by cookie, from its own view, is still no owner
    let reader = login_cookie(a, &bearer(&t.reader));
    let rp = page(a, &reader);
    let r = send(&reader, "GET", "embed-tokens", &rp.vid, &rp.token, "");
    assert_eq!(r.status, 403, "{}", r.text());
    // revoke from the screen
    let r = send(
        &cookie,
        "POST",
        "embed-revoke",
        &p.vid,
        &p.token,
        &json!({"id": id}).to_string(),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    let r = send(&cookie, "GET", "embed-tokens", &p.vid, &p.token, "");
    assert_eq!(r.json()["tokens"], json!([]));
}

/// A frame exports only what its token allows, under the token's roles; every other export is
/// refused, whatever the page asks.
#[test]
fn a_frame_exports_only_what_its_token_allows() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("embed-exports");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    let card_name = roles_shop(a, &t.editor);
    run(
        a,
        &t.editor,
        "visual.add",
        json!({"page": "Main", "visual_type": "clusteredColumnChart", "x": 120, "y": 0, "width": 300, "height": 200,
               "fields": [{"role": "Category", "field": "Sales[Email]"}, {"role": "Y", "field": "[Total]"}]}),
    );
    run(a, &t.editor, "file.save", json!({}));
    // the values a PDF's structure gives beside its charts
    let values = |f: &Response| -> Vec<String> {
        let info = bicraft_render::pdf_read::inspect(&f.body).unwrap();
        let cells = info.structure.into_iter().filter(|n| n.role == "TD");
        cells.filter_map(|n| n.said).collect()
    };
    // a frame whose token was issued with `export` (under `roles`): its bearer line and view
    let frame = |roles: &[&str], export: Value| {
        let mut body = json!({"file": "roles.pbip", "model_roles": roles});
        if !export.is_null() {
            body["export"] = export;
        }
        let r = ask_token(a, &bearer(&ow), &body);
        assert_eq!(r.status, 200, "{}", r.text());
        let token = r.json()["token"].as_str().unwrap().to_string();
        (bearer(&token), embed_view(a, &token))
    };
    let pdf_of = json!({"action": "export_pdf", "page": "Main"});
    let data_of = json!({"action": "export_data", "page": "Main", "visual": card_name, "format": "csv"});
    let others = [
        json!({"action": "export_png", "page": "Main"}),
        json!({"action": "document"}),
        json!({"action": "convert", "format": "pbix"}),
        json!({"action": "redact"}),
    ];
    let allowed = |auth: &str, p: &Page| {
        let r = request(a, "GET", &format!("/w/a/view/api/state?v={}", p.vid), auth, b"");
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()["view"]["embed_export"].clone()
    };
    let export = |auth: &str, p: &Page, action: &Value| interact(a, auth, p, action);
    let file = |auth: &str, p: &Page, r: Response| {
        assert_eq!(r.status, 200, "{}", r.text());
        let url = r.json()["result"]["download"].as_str().unwrap().to_string();
        fetch_export(a, auth, p, &url)
    };

    // by default nothing, with roles or without (a whole-file Convert included)
    for roles in [&[][..], &["East"][..]] {
        let (auth, p) = frame(roles, Value::Null);
        assert_eq!(allowed(&auth, &p), json!({"pdf": false, "data": false}));
        let print = json!({"action": "print", "page": "Main"});
        let pages = json!({"action": "export_pdf", "pages": ["Main"]});
        for action in [&pdf_of, &data_of, &print, &pages].into_iter().chain(&others) {
            let r = export(&auth, &p, action);
            assert_eq!(r.status, 403, "{roles:?} {action}: {}", r.text());
        }
    }

    // data only: the rows of the token's role, and no PDF
    let (auth, p) = frame(&["East"], json!(["data"]));
    assert_eq!(allowed(&auth, &p), json!({"pdf": false, "data": true}));
    let csv = file(&auth, &p, export(&auth, &p, &data_of)).text();
    assert!(csv.contains("150") && !csv.contains("162"), "{csv}");
    for action in [&pdf_of].into_iter().chain(&others) {
        assert_eq!(export(&auth, &p, action).status, 403, "{action}");
    }

    // PDF only: the page and Print, no data
    let (auth, p) = frame(&["East"], json!(["pdf"]));
    let f = file(&auth, &p, export(&auth, &p, &pdf_of));
    assert!(f.body.starts_with(b"%PDF-"), "{}", f.status);
    assert!(values(&f).is_empty(), "{:?}", values(&f));
    let print = json!({"action": "print", "page": "Main"});
    assert_eq!(export(&auth, &p, &print).status, 200);
    for action in [&data_of].into_iter().chain(&others) {
        assert_eq!(export(&auth, &p, action).status, 403, "{action}");
    }

    // both: the PDF gives its charts' values, those of the token's role
    let (auth, p) = frame(&["East"], json!(["pdf", "data"]));
    let f = file(&auth, &p, export(&auth, &p, &pdf_of));
    assert_eq!(values(&f), ["50", "100"]);

    // the list says what each token allows; anything else is refused when the token is made
    let list = listed(a, &bearer(&ow)).json();
    let tokens = list["tokens"].as_array().unwrap();
    assert!(tokens.iter().any(|t| t["export"] == json!(["pdf"])), "{tokens:?}");
    assert!(tokens.iter().any(|t| t["export"] == json!([])), "{tokens:?}");
    for bad in [json!("pdf"), json!(["all"]), json!([7])] {
        let body = json!({"file": "roles.pbip", "export": bad});
        assert_eq!(ask_token(a, &bearer(&ow), &body).status, 400, "{bad}");
    }
}
