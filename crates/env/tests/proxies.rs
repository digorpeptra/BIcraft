//! Proxies that want more than a user name and a password in clear: Digest, NTLM, and SOCKS 5 ones
//! (docs/dev/proxy.md, "The sign-in"; G636). The proxies are the tests' own, on this machine.

#[path = "../../../testsupport/ntlm.rs"]
mod ntlm;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use bicraft_env::authority::http_agent;
use bicraft_env::proxy::{self, Login, Proxy, Settings};

/// What a proxy was asked: the first line of each request, and the kind of sign-in it came with.
type Seen = Arc<Mutex<Vec<String>>>;

/// A server on this machine that answers each connection by `serve`.
fn listen(serve: impl Fn(TcpStream, &Seen) -> Option<()> + Send + Sync + 'static) -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (seen, serve) = (Seen::default(), Arc::new(serve));
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        for c in listener.incoming().flatten() {
            c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let (log, serve) = (Arc::clone(&log), Arc::clone(&serve));
            std::thread::spawn(move || serve(c, &log));
        }
    });
    (port, seen)
}

/// A request's lines, and its body.
fn request(c: &mut BufReader<TcpStream>) -> Option<(Vec<String>, Vec<u8>)> {
    let mut lines = Vec::new();
    loop {
        let mut l = String::new();
        c.read_line(&mut l).ok().filter(|n| *n > 0)?;
        match l.trim_end() {
            "" => break,
            l => lines.push(l.to_string()),
        }
    }
    let length = header(&lines, "content-length").and_then(|v| v.parse().ok());
    let mut body = vec![0; length.unwrap_or(0)];
    c.read_exact(&mut body).ok()?;
    Some((lines, body))
}

fn header(lines: &[String], name: &str) -> Option<String> {
    lines
        .iter()
        .filter_map(|l| l.split_once(": "))
        .find_map(|(n, v)| n.eq_ignore_ascii_case(name).then(|| v.to_string()))
}

/// The site behind the proxies: it answers how long the body was, and says when a proxy's sign-in reached it.
fn site(c: TcpStream) -> Option<()> {
    let mut c = BufReader::new(c);
    let (lines, body) = request(&mut c)?;
    let leaked = header(&lines, "proxy-authorization").is_some();
    let text = format!("{} {leaked}", body.len());
    let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{text}", text.len());
    c.get_mut().write_all(answer.as_bytes()).ok()
}

/// Once the sign-in is good: the site at `port` answers, whatever its name was.
fn pass(mut c: BufReader<TcpStream>, lines: &[String], body: &[u8], port: u16) -> Option<()> {
    let mut s = TcpStream::connect(("127.0.0.1", port)).ok()?;
    let own = |l: &&String| !l.to_ascii_lowercase().starts_with("proxy-");
    let kept: Vec<&str> = lines.iter().filter(own).map(String::as_str).collect();
    s.write_all(format!("{}\r\n\r\n", kept.join("\r\n")).as_bytes())
        .ok()?;
    s.write_all(body).ok()?;
    std::io::copy(&mut s, c.get_mut()).ok().map(|_| ())
}

fn refuse(c: &mut BufReader<TcpStream>, offers: &str) -> Option<()> {
    let text = "not yet";
    let no = format!(
        "HTTP/1.1 407 No\r\n{offers}Content-Length: {}\r\n\r\n{text}",
        text.len()
    );
    c.get_mut().write_all(no.as_bytes()).ok()
}

/// A proxy whose nonce is good for `uses` requests; its answers are computed as RFC 7616 says, here.
fn digest_proxy(site: u16, uses: usize) -> (u16, Seen) {
    let asked = Mutex::new(0usize);
    listen(move |c, seen| {
        let mut c = BufReader::new(c);
        let (lines, body) = request(&mut c)?;
        let given = header(&lines, "proxy-authorization").unwrap_or_default();
        let kind = given.split(' ').next().unwrap_or_default().to_string();
        seen.lock().unwrap().push(kind);
        let mut asked = asked.lock().unwrap();
        let nonce = format!("n{}", *asked / uses);
        let param = |name: &str| -> String {
            let at = given.find(&format!(" {name}=")).map(|i| i + name.len() + 2);
            let v = at.map_or("", |i| &given[i..]);
            v.split(',').next().unwrap().trim_matches('"').to_string()
        };
        let md5 = |t: String| format!("{:x}", md5::compute(t));
        let who = md5("jane:the net:hunter2".into());
        let mut first = lines[0].split(' ');
        let what = md5(format!("{}:{}", first.next()?, first.next()?));
        let good = md5(format!(
            "{who}:{nonce}:{}:{}:auth:{what}",
            param("nc"),
            param("cnonce")
        ));
        if param("response") == good && param("nonce") == nonce {
            *asked += 1;
            drop(asked);
            return pass(c, &lines, &body, site);
        }
        let offer = format!(
            "Proxy-Authenticate: Negotiate\r\nProxy-Authenticate: Digest realm=\"the net\", qop=\"auth\", nonce=\"{nonce}\"\r\n"
        );
        refuse(&mut c, &offer)
    })
}

/// A proxy that wants NTLM's three messages on one connection.
fn ntlm_proxy(site: u16) -> (u16, Seen) {
    listen(move |c, seen| {
        let mut c = BufReader::new(c);
        let mut challenged = false;
        loop {
            let (lines, body) = request(&mut c)?;
            let given = header(&lines, "proxy-authorization").unwrap_or_default();
            let token = given.strip_prefix("NTLM ").unwrap_or_default();
            let token = BASE64_STANDARD.decode(token).unwrap();
            let step = token.get(8).copied().unwrap_or(0);
            seen.lock().unwrap().push(step.to_string());
            let user: Vec<u8> = "jane".encode_utf16().flat_map(u16::to_le_bytes).collect();
            if step == 3 && challenged && token.windows(user.len()).any(|w| w == user) {
                return pass(c, &lines, &body, site);
            }
            let mut offer = "Proxy-Authenticate: NTLM\r\n".to_string();
            if step == 1 {
                challenged = true;
                let token = BASE64_STANDARD.encode(ntlm::challenge());
                offer = format!("Proxy-Authenticate: NTLM {token}\r\n");
            }
            refuse(&mut c, &offer)?;
        }
    })
}

/// A SOCKS 5 proxy that wants a user name and a password; it writes down the name it was asked for.
fn socks_proxy(site: u16) -> (u16, Seen) {
    listen(move |mut c, seen| {
        let mut read = |n: usize| -> Option<Vec<u8>> {
            let mut b = vec![0; n];
            c.read_exact(&mut b).ok().map(|()| b)
        };
        let n = read(2)?[1];
        assert!(read(n.into())?.contains(&2));
        c.write_all(&[5, 2]).ok()?;
        let mut read = |n: usize| -> Option<Vec<u8>> {
            let mut b = vec![0; n];
            c.read_exact(&mut b).ok().map(|()| b)
        };
        let n = read(2)?[1];
        let user = read(n.into())?;
        let n = read(1)?[0];
        let good = user == b"jane" && read(n.into())? == b"hunter2";
        c.write_all(&[1, u8::from(!good)]).ok()?;
        let mut head = [0; 5];
        c.read_exact(&mut head).ok()?;
        let mut name = vec![0; usize::from(head[4]) + 2];
        c.read_exact(&mut name).ok()?;
        name.truncate(name.len() - 2);
        seen.lock().unwrap().push(String::from_utf8(name).ok()?);
        c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).ok()?;
        let mut s = TcpStream::connect(("127.0.0.1", site)).ok()?;
        let (mut up, mut down) = (c.try_clone().ok()?, s.try_clone().ok()?);
        std::thread::spawn(move || std::io::copy(&mut up, &mut down));
        std::io::copy(&mut s, &mut c).ok().map(|_| ())
    })
}

/// Requests from now on go through `address`, signed in as jane.
fn through(address: &str, password: &str) {
    let mut p = Proxy::parse(address, "BICRAFT_PROXY").unwrap();
    p.login = Some(Login {
        user: "jane".into(),
        password: password.into(),
    });
    proxy::set(Some(Settings::new(Some(p), "")));
}

/// A request with a body of `length` bytes: what the site says of it.
fn post(length: usize) -> Result<String, String> {
    let agent = http_agent(ureq::Agent::config_builder().build());
    let sent = agent
        .post("http://data.example.test/x?y=1")
        .send("b".repeat(length));
    let mut r = sent.map_err(|e| e.to_string())?;
    r.body_mut().read_to_string().map_err(|e| e.to_string())
}

/// One test, as the proxy is the process's.
#[test]
fn a_proxy_is_signed_in_on_in_the_way_it_asks_for() {
    let (site, _) = listen(|c, _| site(c));
    let all = |seen: &Seen| std::mem::take(&mut *seen.lock().unwrap());

    // Digest: asked for once, then right at the first try until the nonce is over; the body goes whole
    let (port, seen) = digest_proxy(site, 3);
    through(&format!("http://127.0.0.1:{port}"), "hunter2");
    for length in [0, 100_000, 1] {
        assert_eq!(post(length), Ok(format!("{length} false")));
    }
    assert_eq!(all(&seen), ["Basic", "Digest", "Digest", "Digest"]);
    assert_eq!(post(9), Ok("9 false".into()));
    assert_eq!(all(&seen), ["Digest", "Digest"], "a nonce that is over");
    through(&format!("http://127.0.0.1:{port}"), "wrong!");
    let e = post(1).unwrap_err();
    assert!(e.contains("did not accept") && !e.contains("wrong!"), "{e}");
    assert!(all(&seen).len() < 4, "an account may close after a few tries");

    // NTLM: three messages on one connection
    let (port, seen) = ntlm_proxy(site);
    through(&format!("http://127.0.0.1:{port}"), "hunter2");
    assert_eq!(post(100_000), Ok("100000 false".into()));
    assert_eq!(all(&seen), ["0", "1", "3"]);
    assert_eq!(post(5), Ok("5 false".into()));
    assert_eq!(all(&seen), ["1", "3"]);

    // SOCKS: the proxy finds the name
    let (port, seen) = socks_proxy(site);
    through(&format!("socks5h://127.0.0.1:{port}"), "hunter2");
    assert_eq!(post(7), Ok("7 false".into()));
    assert_eq!(all(&seen), ["data.example.test"]);
    through(&format!("socks5h://127.0.0.1:{port}"), "wrong!");
    let e = post(1).unwrap_err();
    assert!(e.contains("did not accept") && !e.contains("wrong!"), "{e}");
}
