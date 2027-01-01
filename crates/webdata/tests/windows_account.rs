//! A web source that wants a Windows account (NTLM over HTTP, [MS-NTHT]), on this machine: the sign-in, a request
//! with a body, an account that is refused, and what a server cannot make of the crate that signs in.

#[path = "../../../testsupport/ntlm.rs"]
mod ntlm;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use bicraft_webdata::Settings;
use bicraft_webdata::auth::{Credential, Secret, Store};
use bicraft_webdata::http::{Client, Request};

/// Of each request, in order: the connection it came on, its method, the NTLM message it carries (0: none) and
/// the length of its body.
type Seen = Arc<Mutex<Vec<(usize, String, u8, usize)>>>;

fn serve(c: TcpStream, on: usize, seen: &Seen, offer: &str) -> Option<()> {
    let mut c = BufReader::new(c);
    let (mut challenged, mut signed) = (false, false);
    loop {
        let (mut lines, mut line) = (Vec::new(), String::new());
        while c.read_line(&mut line).ok()? > 0 && !line.trim().is_empty() {
            lines.push(std::mem::take(&mut line).trim().to_string());
        }
        let header = |name: &str| {
            let of = |l: &String| {
                let (n, v) = l.split_once(": ")?;
                n.eq_ignore_ascii_case(name).then(|| v.to_string())
            };
            lines.iter().find_map(of)
        };
        let mut body = vec![0; header("content-length").map_or(0, |v| v.parse().unwrap())];
        c.read_exact(&mut body).ok()?;
        let given = header("authorization").unwrap_or_default();
        let token = given.strip_prefix("NTLM ").unwrap_or_default();
        let token = BASE64_STANDARD.decode(token).unwrap();
        let step = token.get(8).copied().unwrap_or(0);
        let method = lines.first()?.split(' ').next()?.to_string();
        seen.lock().unwrap().push((on, method, step, body.len()));
        let user: Vec<u8> = "jane".encode_utf16().flat_map(u16::to_le_bytes).collect();
        signed |= step == 3 && challenged && token.windows(user.len()).any(|w| w == user);
        let (status, offer) = match step {
            _ if signed || offer.is_empty() => ("200 OK", String::new()),
            1 if offer == "NTLM" => {
                challenged = true;
                let token = BASE64_STANDARD.encode(ntlm::challenge());
                ("401 Unauthorized", format!("NTLM {token}"))
            }
            _ => ("401 Unauthorized", offer.to_string()),
        };
        let says = format!("{} bytes", body.len());
        write!(
            c.get_mut(),
            "HTTP/1.1 {status}\r\nWWW-Authenticate: Negotiate\r\nWWW-Authenticate: {offer}\r\nContent-Length: {}\r\n\r\n{says}",
            says.len()
        )
        .ok()?;
    }
}

/// A server that offers `offer`; without one, it asks for no sign-in.
fn site(offer: &'static str) -> (String, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/odata", listener.local_addr().unwrap());
    let seen = Seen::default();
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        for (on, c) in listener.incoming().flatten().enumerate() {
            c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let log = Arc::clone(&log);
            std::thread::spawn(move || serve(c, on, &log, offer));
        }
    });
    (url, seen)
}

fn ask(url: &str, user: &str, body: Option<&[u8]>) -> Result<(u16, String), String> {
    let store = Store::default();
    let password = Secret::new("hunter2");
    store.set(
        url,
        Credential::Windows {
            user: user.into(),
            password,
        },
    );
    let client = Client::with_credentials(Settings::default(), Some(store.lookup()));
    let request = Request {
        url: url.into(),
        headers: Vec::new(),
        body: body.map(<[u8]>::to_vec),
        timeout: None,
        api_key_name: None,
    };
    let r = client.send(&request, 1 << 20, true).map_err(|e| e.message)?;
    Ok((r.status, String::from_utf8_lossy(&r.body).into_owned()))
}

#[test]
fn a_windows_account_signs_in_on_one_connection() {
    let all = |seen: &Seen| std::mem::take(&mut *seen.lock().unwrap());
    let (url, seen) = site("NTLM");
    let get = |step| (0, "GET".to_string(), step, 0);
    assert_eq!(ask(&url, "NET\\jane", None), Ok((200, "0 bytes".into())));
    assert_eq!(all(&seen), [get(1), get(3)]);

    // the body goes once, when the server knows who sends it
    assert_eq!(
        ask(&url, "jane", Some(&[7; 70_000])),
        Ok((200, "70000 bytes".into()))
    );
    let steps: Vec<(u8, usize)> = all(&seen).iter().map(|s| (s.2, s.3)).collect();
    assert_eq!(steps, [(1, 0), (3, 70_000)]);

    // a refused account: the server's 401, after one try
    assert_eq!(ask(&url, "NET\\john", None).map(|r| r.0), Ok(401));
    assert_eq!(all(&seen).len(), 2);
}

#[test]
fn a_server_without_ntlm_is_asked_or_named_as_such() {
    let (url, seen) = site("");
    assert_eq!(ask(&url, "jane", Some(b"abc")), Ok((200, "3 bytes".into())));
    let bodies: Vec<usize> = seen.lock().unwrap().iter().map(|s| s.3).collect();
    assert_eq!(bodies, [0, 3]);

    let (url, _) = site("Basic realm=\"x\"");
    let e = ask(&url, "jane", None).unwrap_err();
    assert!(e.contains("does not offer NTLM") && !e.contains("hunter2"), "{e}");

    // a challenge whose parts lie outside it
    let (url, _) = site("NTLM TlRMTVNTUAACAAAA/////////w==");
    let e = ask(&url, "jane", None).unwrap_err();
    assert!(e.contains("not readable"), "{e}");
}
