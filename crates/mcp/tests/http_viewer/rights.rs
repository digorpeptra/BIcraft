//! Rights that end while a browser is open, and what one identity may take of what a server shares
//! between all of them (docs/dev/auth.md, "What an ended right closes" and "Shares").

use super::*;

/// [`config`] with the editor an owner.
fn owned(t: &Tokens) -> HttpConfig {
    let mut c = auth(t, false);
    c.acl
        .grants
        .push(Grant::parse_text_as("token:ed=a", Access::Owner).unwrap());
    HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        ..HttpConfig::default()
    }
}

/// The path of a new one-time login link of `who`.
pub(super) fn login_link(a: SocketAddr, who: &str) -> String {
    let r = request(a, "POST", "/w/a/view/login", who, b"");
    assert_eq!(r.status, 200, "{}", r.text());
    let url = r.json()["url"].as_str().unwrap().to_string();
    let path = url.split_once("127.0.0.1").unwrap().1;
    path[path.find('/').unwrap()..].to_string()
}

/// An event stream of the viewer (`events`, or the control channel's), read as it comes.
pub(super) struct Stream(TcpStream);

impl Stream {
    pub(super) fn open(a: SocketAddr, auth: &str, route: &str, vid: &str) -> Stream {
        let mut s = TcpStream::connect(a).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        write!(
            s,
            "GET /w/a/view/api/{route}?v={vid} HTTP/1.1\r\nHost: 127.0.0.1\r\n{auth}\r\n"
        )
        .unwrap();
        // the server has let it in
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        let start = std::time::Instant::now();
        while !head.ends_with(b"\r\n\r\n") && start.elapsed().as_secs() < 10 {
            if matches!(s.read(&mut byte), Ok(1)) {
                head.push(byte[0]);
            }
        }
        assert!(
            head.starts_with(b"HTTP/1.1 200"),
            "{}",
            String::from_utf8_lossy(&head)
        );
        Stream(s)
    }

    /// Whether the server ends the stream within `secs`.
    pub(super) fn ends_within(&mut self, secs: u64) -> bool {
        let start = std::time::Instant::now();
        let mut buf = [0u8; 4096];
        while start.elapsed().as_secs() < secs {
            if matches!(self.0.read(&mut buf), Ok(0)) {
                return true;
            }
        }
        false
    }
}

/// "End every login" ends the links not opened yet too: one that went to the wrong person is why an
/// owner asks for it.
#[test]
fn ending_every_login_ends_the_links_not_opened_yet() {
    let t = tokens();
    let dir = workspace("rights-links");
    let server = start(&dir, owned(&t));
    let a = server.addr();
    let ed = bearer(&t.editor);
    let link = login_link(a, &bearer(&t.reader));
    let p = page(a, &ed);
    assert_eq!(logout(a, &ed, &p, br#"{"all": true}"#).status, 200);
    let r = request(a, "GET", &link, "", b"");
    assert_eq!(r.status, 404, "{}", r.head);
    // a link asked for afterwards opens
    let later = login_link(a, &bearer(&t.reader));
    assert_eq!(request(a, "GET", &later, "", b"").status, 303);
}

/// A page left open hears that its login ended: its streams end, the one an agent's requests come
/// through included, while another login's go on.
#[test]
fn the_streams_of_a_page_end_with_its_login() {
    let t = tokens();
    let dir = workspace("rights-streams");
    let control = bicraft_mcp::ControlToken::new(&"c".repeat(40)).unwrap();
    let server = start(
        &dir,
        HttpConfig {
            viewer_control: Some(control),
            ..owned(&t)
        },
    );
    let a = server.addr();
    let ed = bearer(&t.editor);
    let (gone, stays) = (login_cookie(a, &ed), login_cookie(a, &ed));
    let (p, q) = (page(a, &gone), page(a, &stays));
    let mut ends: Vec<Stream> = ["events", "control/events"]
        .iter()
        .map(|r| Stream::open(a, &gone, r, &p.vid))
        .collect();
    let mut lasts = Stream::open(a, &stays, "events", &q.vid);
    assert!(!ends[0].ends_within(1), "the stream of a login that holds ended");
    // the login ends from another window of the same browser
    let window = page(a, &gone);
    assert_eq!(logout(a, &gone, &window, b"").json()["ended"], 1);
    for (i, s) in ends.iter_mut().enumerate() {
        assert!(s.ends_within(15), "stream {i} outlives its login");
    }
    assert!(!lasts.ends_within(1), "another login's stream ended");
}

/// The same of an API token taken out of its file: the stream it opened ends.
#[test]
fn a_stream_ends_with_the_api_token_that_opened_it() {
    let t = tokens();
    let dir = workspace("rights-token");
    let files = TempDir::new("rights-token-file");
    let file = files.path().join("tokens.json");
    let write = |list: &[(&str, &str)]| {
        let entries: Vec<Value> = list
            .iter()
            .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
            .collect();
        std::fs::write(&file, json!({ "tokens": entries }).to_string()).unwrap();
    };
    write(&[("rd", &t.reader), ("rd2", &t.reader2)]);
    let mut c = AuthConfig::default();
    c.add_tokens_file(&file).unwrap();
    for g in ["token:rd=a", "token:rd2=a"] {
        c.acl
            .grants
            .push(Grant::parse_text_as(g, Access::Reader).unwrap());
    }
    let auth = Arc::new(Authenticator::new(c).unwrap());
    let server = start(
        &dir,
        HttpConfig {
            auth: Some(Arc::clone(&auth)),
            ..HttpConfig::default()
        },
    );
    let a = server.addr();
    let (rd, rd2) = (bearer(&t.reader), bearer(&t.reader2));
    let (p, q) = (page(a, &rd), page(a, &rd2));
    let mut ends = Stream::open(a, &rd, "events", &p.vid);
    let mut lasts = Stream::open(a, &rd2, "events", &q.vid);
    write(&[("rd2", &t.reader2)]);
    assert_eq!(auth.reload_tokens().unwrap(), Some(1));
    assert!(ends.ends_within(15), "the stream outlives its token");
    assert!(!lasts.ends_within(1), "another token's stream ended");
}

/// One identity asking for links without opening them leaves room for the others', and so do its
/// open logins.
#[test]
fn one_identity_does_not_take_every_login() {
    let t = tokens();
    let dir = workspace("rights-login-share");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let rd = bearer(&t.reader);
    let first = login_link(a, &bearer(&t.reader2));
    for _ in 0..1100 {
        login_link(a, &rd);
    }
    // the other's link asked for before still opens, and new ones are given
    let r = request(a, "GET", &first, "", b"");
    assert_eq!(r.status, 303, "{}", r.head);
    login_cookie(a, &bearer(&t.reader2));
}

/// One identity loading pages pushes out its own views, not those others have open.
#[test]
fn one_identity_does_not_push_out_the_others_views() {
    let t = tokens();
    let dir = workspace("rights-view-share");
    let server = start(
        &dir,
        HttpConfig {
            max_viewers: 4,
            ..config(&t)
        },
    );
    let a = server.addr();
    let (rd, rd2, ed) = (bearer(&t.reader), bearer(&t.reader2), bearer(&t.editor));
    let (one, other) = (page(a, &rd2), page(a, &ed));
    let mine: Vec<Page> = (0..8).map(|_| page(a, &rd)).collect();
    state(a, &rd2, &one);
    state(a, &ed, &other);
    state(a, &rd, mine.last().unwrap());
    let r = request(
        a,
        "GET",
        &format!("/w/a/view/api/state?v={}", mine[0].vid),
        &rd,
        b"",
    );
    assert_eq!(r.status, 404, "its own oldest view made room");
}
