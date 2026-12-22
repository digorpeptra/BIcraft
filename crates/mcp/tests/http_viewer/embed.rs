//! Embedding a report in another site (docs/embedding.md): the embed page framed only by the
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
fn embed_config(t: &Tokens, owner: &str, embedding: bool) -> HttpConfig {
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
    let r = request(a, "GET", "/w/a/view/", &rd, b"");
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
    for path in ["/w/a/view/", "/w/a/view/app/"] {
        let r = request(a, "GET", path, &rd, b"");
        assert_eq!(ancestors(&csp(&r)), "frame-ancestors 'none'", "{path}");
        assert!(!csp(&r).contains(FRAMER), "{path}");
    }
}

/// `POST /w/a/view/embed-token` as `auth`.
fn ask_token(a: SocketAddr, auth: &str, body: &Value) -> Response {
    request(
        a,
        "POST",
        "/w/a/view/embed-token",
        &format!("{auth}Content-Type: application/json\r\n"),
        body.to_string().as_bytes(),
    )
}

/// The document view an embed token opens (`POST api/session` with no body).
fn embed_view(a: SocketAddr, token: &str) -> Page {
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
        ttl_secs: 600,
    };
    embed::issue(key, &r).unwrap().token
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
    let (second, _) = issue();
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
    let now = embed::now_secs();
    let token = |life: u64| {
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
    let (short, long) = (token(8), token(600));
    let (mut ends, p) = open(&short);
    let (mut lasts, _) = open(&long);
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
    assert!(!ended(&mut ends), "ended before its token's expiry");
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
