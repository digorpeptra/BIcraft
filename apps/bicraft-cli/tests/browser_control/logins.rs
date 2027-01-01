//! A page left open while its reader's sign-in ends (docs/dev/auth.md, "What an ended right closes"; G436):
//! the browser login an owner ends, and the session of a sign-in proxy that runs out under the page, its
//! event stream first. The report must leave the screen, and the page say why.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bicraft_auth::tokens;
use serde_json::{Value, json};

use super::embedding::{FILE, SOON, START, Setup, http};
use super::{Page, Which, driven, free_port, shots_dir, spawn};

/// What the page says, whichever its element.
const ENDED: &str = "(document.body?.innerText ?? '').includes('Your access to this report has ended')";

/// The words of the report: those of the app for a screen reader, or the simple page itself.
fn words(p: &mut dyn Page) -> String {
    p.eval("(document.getElementById('bicraft_words') ?? document.body)?.innerText")
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// The report was on the page, and is not any more: neither its figure nor its names.
fn gone(p: &mut dyn Page, before: &str) {
    assert!(before.contains("162") && before.contains("Pears"), "{before}");
    let after = words(p);
    for left in ["162", "Pears", "Overview"] {
        assert!(!after.contains(left), "`{left}` stays: {after}");
    }
}

/// A reader's page opened from a login link, then every login of the workspace ended by its owner.
pub fn a_page_left_open_says_that_its_login_ended(which: Which) {
    let Some(browser) = driven(which) else { return };
    let set = Setup::new("login-ended");
    let reader = tokens::generate().unwrap();
    let entry =
        |name: &str, token: &str| tokens::entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]);
    let list = json!([entry("portal", &set.owner), entry("ana", &reader)]);
    std::fs::write(set.tmp.join("tokens.json"), list.to_string()).unwrap();
    let Some((_server, at)) = set.serve("http://localhost:1", &["--reader-grant", "token:ana=sales"]) else {
        return;
    };
    let bearer = |t: &str| format!("Authorization: Bearer {t}\r\n");
    let (s, _, b) = http(&at, "POST", "/w/sales/view/login", &bearer(&reader), "");
    assert_eq!(s, 200, "{b}");
    let link: Value = serde_json::from_str(&b).unwrap();
    let mut p = browser.open(&set.tmp.join("profile"), link["url"].as_str().unwrap());
    p.until("location.pathname.endsWith('/view/') || location.pathname.includes('/view/app')");
    p.eval(&format!("location.href = '/w/sales/view/app/?report={FILE}'"));
    let shots = shots_dir(&set.tmp, "login-ended");
    shown(&mut *p);
    let before = words(&mut *p);
    p.picture(&shots.join("1-open.png"));

    // the owner ends them from a page of their own
    let (_, _, html) = http(&at, "GET", "/w/sales/view/?ui=html", &bearer(&set.owner), "");
    let meta = |name: &str| {
        let from = html.split_once(&format!("name=\"{name}\" content=\"")).unwrap().1;
        from.split_once('"').unwrap().0.to_string()
    };
    let headers = format!(
        "{}Origin: http://{at}\r\nContent-Type: application/json\r\nX-Bicraft-Token: {}\r\n",
        bearer(&set.owner),
        meta("bicraft-interact-token")
    );
    let path = format!("/w/sales/view/api/logout?v={}", meta("bicraft-view-id"));
    let (s, _, b) = http(&at, "POST", &path, &headers, "{\"all\": true}");
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"ended\":1"), "{b}");
    p.until(ENDED);
    p.picture(&shots.join("2-ended.png"));
    gone(&mut *p, &before);
}

/// Waits for the report's words, longer than [`Page::until`]: the app starts on a slow processor.
fn shown(p: &mut dyn Page) {
    let start = std::time::Instant::now();
    while !words(p).contains("Pears") || !words(p).contains("162") {
        let late = start.elapsed() > START;
        assert!(!late, "never shown: {}", p.eval("document.body.innerText"));
        p.listen(Duration::from_millis(200));
    }
}

/// How the sign-in proxy answers.
const SIGNED: u8 = 0;
/// The session ran out: 401, as such proxies answer a script.
const REFUSED: u8 = 1;
/// The session ran out: a redirection to the provider's page, on another site.
const SENT_AWAY: u8 = 2;

/// A sign-in proxy before the server at `server`: ana's requests go on with her name.
fn proxy(server: String, state: Arc<AtomicU8>, open: Arc<Mutex<Vec<TcpStream>>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let at = l.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let (server, state, open) = (server.clone(), Arc::clone(&state), Arc::clone(&open));
            std::thread::spawn(move || relay(c, &server, &state, &open));
        }
    });
    at
}

fn relay(mut c: TcpStream, server: &str, state: &AtomicU8, open: &Mutex<Vec<TcpStream>>) -> Option<()> {
    let mut r = BufReader::new(c.try_clone().ok()?);
    let (mut head, mut length) = (String::new(), 0u64);
    loop {
        let mut line = String::new();
        r.read_line(&mut line).ok().filter(|n| *n > 0)?;
        let lower = line.to_ascii_lowercase();
        if let Some(n) = lower.strip_prefix("content-length:") {
            length = n.trim().parse().ok()?;
        }
        if line.trim().is_empty() {
            break;
        }
        if !lower.starts_with("connection:") {
            head.push_str(&line);
        }
    }
    let answer = match state.load(Ordering::SeqCst) {
        REFUSED => "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        SENT_AWAY => {
            "HTTP/1.1 302 Found\r\nLocation: http://localhost:9/authorize?client_id=bi\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        }
        _ => "",
    };
    if !answer.is_empty() {
        return c.write_all(answer.as_bytes()).ok();
    }
    let mut up = TcpStream::connect(server).ok()?;
    open.lock()
        .unwrap()
        .extend([c.try_clone().ok()?, up.try_clone().ok()?]);
    write!(up, "{head}X-Forwarded-User: ana\r\nConnection: close\r\n\r\n").ok()?;
    std::io::copy(&mut (&mut r).take(length), &mut up).ok()?;
    let _ = std::io::copy(&mut up, &mut c);
    let _ = c.shutdown(Shutdown::Both);
    Some(())
}

/// The session on a sign-in proxy runs out while the page is open: its stream is cut, and what it asks next is
/// refused, or sent to the provider's page.
pub fn a_page_left_open_behind_a_sign_in_proxy_says_that_the_session_ended(which: Which) {
    let Some(browser) = driven(which) else { return };
    let set = Setup::new("proxy-ended");
    let listen = format!("127.0.0.1:{}", free_port());
    let root = set.tmp.join("root").to_string_lossy().into_owned();
    let (state, open) = (Arc::new(AtomicU8::new(SIGNED)), Arc::new(Mutex::new(Vec::new())));
    let at = proxy(listen.clone(), Arc::clone(&state), Arc::clone(&open));
    let public = format!("http://{at}");
    let args = [
        "serve",
        "--root",
        &root,
        "--listen",
        &listen,
        "--trusted-proxy",
        "127.0.0.1/32",
        "--reader-grant",
        "user:ana=sales",
        "--grant",
        "user:ed=sales",
        "--public-url",
        &public,
        "--allow-host",
        &listen,
        "--drain-on-stdin-close",
    ];
    let Some(_server) = spawn(&args, &listen) else {
        return;
    };
    open_for_editors(&listen, "X-Forwarded-User: ed\r\n");
    let shots = shots_dir(&set.tmp, "proxy-ended");
    let app = format!("app/?report={FILE}");
    for (how, name, page) in [
        (REFUSED, "refused", app.as_str()),
        (SENT_AWAY, "sent-away", &app),
        (SENT_AWAY, "sent-away-simple", "?ui=html"),
    ] {
        state.store(SIGNED, Ordering::SeqCst);
        let url = format!("{public}/w/sales/view/{page}");
        let mut p = browser.open(&set.tmp.join(name), &url);
        shown(&mut *p);
        let before = words(&mut *p);
        // a stream that ends by itself, its session still good, is opened again and nothing is said
        cut(&open);
        p.listen(Duration::from_secs(4));
        assert_eq!(p.eval(ENDED), false, "{name}: {}", words(&mut *p));
        assert!(words(&mut *p).contains("162"));
        state.store(how, Ordering::SeqCst);
        cut(&open);
        let start = std::time::Instant::now();
        while p.eval(ENDED) != true {
            assert!(
                start.elapsed() < SOON,
                "{name}: the page says {}",
                p.eval("document.body.innerText")
            );
            p.listen(Duration::from_millis(200));
        }
        p.picture(&shots.join(format!("{name}.png")));
        gone(&mut *p, &before);
    }
}

/// The report opened by an editor, `who` in headers: what the simple page and an editor's window show.
fn open_for_editors(at: &str, who: &str) {
    let open_file = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "open_file", "arguments": {"path": FILE}, "_meta": {
            "io.modelcontextprotocol/protocolVersion": bicraft_mcp::http::HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}});
    let headers = format!(
        "{who}Content-Type: application/json\r\nAccept: application/json\r\n\
         MCP-Protocol-Version: {}\r\nMcp-Method: tools/call\r\nMcp-Name: open_file\r\n",
        bicraft_mcp::http::HTTP_PROTOCOL_VERSION
    );
    let (s, _, b) = http(at, "POST", "/w/sales/mcp", &headers, &open_file.to_string());
    assert_eq!(s, 200, "{b}");
}

fn cut(open: &Mutex<Vec<TcpStream>>) {
    for s in open.lock().unwrap().drain(..) {
        let _ = s.shutdown(Shutdown::Both);
    }
}

/// The owner's screen for embed tokens (docs/dev/embedding.md, "The owner's screen"), worked from the page's own
/// elements as a screen reader works it: a token made for a role opens the report in a frame's view under
/// that role, is listed, and ended there it opens nothing any more.
pub fn an_owner_makes_and_ends_an_embed_token_in_a_browser(which: Which) {
    let Some(browser) = driven(which) else { return };
    let set = Setup::new("owner-screen");
    let Some((_server, at)) = set.serve("https://portal.example.com", &[]) else {
        return;
    };
    let bearer = format!("Authorization: Bearer {}\r\n", set.owner);
    open_for_editors(&at, &bearer);
    let (s, _, b) = http(&at, "POST", "/w/sales/view/login", &bearer, "");
    assert_eq!(s, 200, "{b}");
    let link: Value = serde_json::from_str(&b).unwrap();
    let mut p = browser.open(&set.tmp.join("profile"), link["url"].as_str().unwrap());
    p.until("location.pathname.endsWith('/view/') || location.pathname.includes('/view/app')");
    p.eval("location.href = '/w/sales/view/app/'");
    let shots = shots_dir(&set.tmp, "owner-screen");
    const WINDOW: &str = "document.getElementById('bicraft_words_window')";
    let there = |p: &mut dyn Page, what: &str, script: &str, time: Duration| {
        let start = std::time::Instant::now();
        while p.eval(script) != true {
            let said = p.eval(&format!("{WINDOW}?.innerText"));
            assert!(start.elapsed() < time, "{what}: the page says {said}");
            p.listen(Duration::from_millis(200));
        }
    };
    there(
        &mut *p,
        "the window's own words",
        &format!("({WINDOW}?.querySelectorAll('button').length ?? 0) > 0"),
        START,
    );
    p.eval(&format!("{WINDOW}.querySelector('button').click()"));
    let click = |p: &mut dyn Page, name: &str| {
        let script = format!(
            "(() => {{ const b = [...{WINDOW}.querySelectorAll('button, input')].find(b => \
             (b.textContent || b.getAttribute('aria-label') || b.labels?.[0]?.textContent || '').trim().startsWith({})); \
             if (!b) return false; b.focus(); b.click(); return true; }})()",
            json!(name)
        );
        there(p, name, &script, SOON);
        p.listen(Duration::from_millis(500));
    };
    click(&mut *p, "Embed");
    click(&mut *p, "East");
    p.picture(&shots.join("1-asked.png"));
    click(&mut *p, "Make a token");
    // (of the elements that end with one: in the window's whole text the next button's words follow it at once)
    let token = format!(
        "([...{WINDOW}.querySelectorAll('*')].map(e => /bce_[\\w.-]+$/.exec(e.textContent.trim())?.[0])\
         .find(t => t) ?? '')"
    );
    there(&mut *p, "a token", &format!("{token} !== ''"), SOON);
    p.picture(&shots.join("2-made.png"));
    let made = p.eval(&token).as_str().unwrap().to_string();
    let open = || {
        http(
            &at,
            "POST",
            "/w/sales/view/api/session",
            &format!("Authorization: Bearer {made}\r\n"),
            "",
        )
    };
    let (s, _, b) = open();
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("\"reader\""), "{b}");
    click(&mut *p, "Revoke");
    let start = std::time::Instant::now();
    while open().0 != 401 {
        assert!(start.elapsed() < SOON, "the token still opens the report");
        p.listen(Duration::from_millis(200));
    }
    p.picture(&shots.join("3-ended.png"));
}
