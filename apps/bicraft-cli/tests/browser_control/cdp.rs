//! A small client of the Chrome DevTools Protocol (its public description,
//! <https://chromedevtools.github.io/devtools-protocol/>) over the WebSocket protocol (RFC 6455):
//! what a test needs to read a page and the frames of other sites in it, press keys there, read
//! their accessibility tree and take a picture.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// A page of the browser, its frames included.
pub struct Page {
    r: BufReader<TcpStream>,
    next: u64,
    /// The page's session, then those of the frames of another site, the oldest first.
    main: String,
    frames: Vec<String>,
    /// What the pages asked for and wrote on the console, and the responses that refused something.
    pub log: Vec<String>,
}

impl Page {
    /// The page `url` in a new tab of the browser started on `profile` with
    /// `--remote-debugging-port=0`.
    pub fn open(profile: &Path, url: &str) -> Page {
        let file = profile.join("DevToolsActivePort");
        let start = Instant::now();
        let (port, path) = loop {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if let Some((port, path)) = text.trim().split_once('\n') {
                break (port.trim().to_string(), path.trim().to_string());
            }
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "the browser did not start"
            );
            std::thread::sleep(Duration::from_millis(50));
        };
        let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .unwrap();
        let mut r = BufReader::new(s);
        loop {
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
        }
        // [`Page::message`] asks whether there is one
        let short = Some(Duration::from_millis(100));
        r.get_ref().set_read_timeout(short).unwrap();
        let mut p = Page {
            r,
            next: 0,
            main: String::new(),
            frames: Vec::new(),
            log: Vec::new(),
        };
        let t = p.send("", "Target.createTarget", json!({"url": "about:blank"}));
        let attach = json!({"targetId": t["targetId"], "flatten": true});
        let s = p.send("", "Target.attachToTarget", attach);
        p.main = s["sessionId"].as_str().unwrap().to_string();
        p.frames.clear();
        let main = p.main.clone();
        p.watch(&main);
        p.send(&main, "Page.navigate", json!({"url": url}));
        p
    }

    fn watch(&mut self, session: &str) {
        self.send(session, "Runtime.enable", json!({}));
        self.send(session, "Network.enable", json!({}));
        self.send(session, "Log.enable", json!({}));
        let auto = json!({"autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true});
        self.send(session, "Target.setAutoAttach", auto);
    }

    /// Fills `buf`, waiting past the socket's short timeout: a message has begun.
    fn fill(&mut self, buf: &mut [u8]) {
        let mut at = 0;
        while at < buf.len() {
            match self.r.read(&mut buf[at..]) {
                Ok(0) => panic!("the browser closed the connection"),
                Ok(n) => at += n,
                Err(e) if waits(&e) => {}
                Err(e) => panic!("{e}"),
            }
        }
    }

    /// The next message, or `None` when none comes within the socket's timeout.
    fn message(&mut self) -> Option<Value> {
        let mut text = Vec::new();
        loop {
            if text.is_empty() {
                match self.r.fill_buf() {
                    Ok(b) => assert!(!b.is_empty(), "the browser closed the connection"),
                    Err(e) if waits(&e) => return None,
                    Err(e) => panic!("{e}"),
                }
            }
            let mut head = [0u8; 2];
            self.fill(&mut head);
            let len = match head[1] & 0x7f {
                126 => {
                    let mut b = [0u8; 2];
                    self.fill(&mut b);
                    u64::from(u16::from_be_bytes(b))
                }
                127 => {
                    let mut b = [0u8; 8];
                    self.fill(&mut b);
                    u64::from_be_bytes(b)
                }
                n => u64::from(n),
            };
            let mut body = vec![0; usize::try_from(len).unwrap()];
            self.fill(&mut body);
            // a text message and its continuations; the browser sends nothing else of use
            if matches!(head[0] & 0x0f, 0 | 1) {
                text.extend(body);
                if head[0] & 0x80 != 0 {
                    return Some(serde_json::from_slice(&text).unwrap());
                }
            }
        }
    }

    fn take(&mut self, m: &Value) {
        let p = &m["params"];
        let line = match m["method"].as_str().unwrap_or_default() {
            "Target.attachedToTarget" => {
                let session = p["sessionId"].as_str().unwrap_or_default().to_string();
                if p["targetInfo"]["type"] == "iframe" {
                    self.frames.push(session.clone());
                    self.watch(&session);
                }
                return;
            }
            "Target.detachedFromTarget" => {
                self.frames.retain(|s| p["sessionId"] != s.as_str());
                return;
            }
            "Runtime.consoleAPICalled" => format!("console: {}", p["args"]),
            "Runtime.exceptionThrown" => format!("exception: {}", p["exceptionDetails"]),
            "Log.entryAdded" => format!("log: {}", p["entry"]["text"]),
            "Network.requestWillBeSent" => format!("{} {}", p["request"]["method"], p["request"]["url"]),
            "Network.responseReceived" if p["response"]["status"].as_u64() >= Some(400) => {
                format!("{} {}", p["response"]["status"], p["response"]["url"])
            }
            _ => return,
        };
        if !line.starts_with('"') {
            eprintln!("[page] {line}");
        }
        self.log.push(line);
    }

    fn send(&mut self, session: &str, method: &str, params: Value) -> Value {
        self.try_send(session, method, params)
            .unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    /// A command and its answer; what happened meanwhile is kept.
    fn try_send(&mut self, session: &str, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        let mut m = json!({"id": id, "method": method, "params": params});
        if !session.is_empty() {
            m["sessionId"] = json!(session);
        }
        let body = m.to_string().into_bytes();
        // a client masks what it sends (RFC 6455, 5.3); a mask of zeros leaves it as it is
        let mut frame = vec![0x81, 0x80 | 127];
        frame.extend((body.len() as u64).to_be_bytes());
        frame.extend([0; 4]);
        frame.extend(body);
        self.r.get_mut().write_all(&frame).unwrap();
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < Duration::from_secs(60), "{method}: no answer");
            let Some(m) = self.message() else { continue };
            if m["id"] == id {
                return match m.get("error") {
                    Some(e) => Err(e.to_string()),
                    None => Ok(m["result"].clone()),
                };
            }
            self.take(&m);
        }
    }

    /// Reads what the browser says for `time`.
    pub fn listen(&mut self, time: Duration) {
        let start = Instant::now();
        while start.elapsed() < time {
            if let Some(m) = self.message() {
                self.take(&m);
            }
        }
    }

    /// The session of the frame of another site, once there is one.
    fn frame(&self) -> Option<String> {
        self.frames.first().cloned()
    }

    /// The value of a script in the page.
    pub fn eval(&mut self, script: &str) -> Value {
        let s = self.main.clone();
        self.eval_in(&s, script).unwrap()
    }

    /// The value of a script in the frame of the other site; null while there is none or it loads.
    pub fn in_frame(&mut self, script: &str) -> Value {
        match self.frame() {
            Some(s) => self.eval_in(&s, script).unwrap_or(Value::Null),
            None => Value::Null,
        }
    }

    fn eval_in(&mut self, session: &str, script: &str) -> Result<Value, String> {
        let p =
            json!({"expression": script, "returnByValue": true, "awaitPromise": true, "userGesture": true});
        let r = self.try_send(session, "Runtime.evaluate", p)?;
        match r.get("exceptionDetails") {
            Some(e) => Err(e.to_string()),
            None => Ok(r["result"].get("value").cloned().unwrap_or(Value::Null)),
        }
    }

    /// Waits until `script`, in the frame, gives something true; its value.
    pub fn wait_in_frame(&mut self, what: &str, script: &str, time: Duration) -> Value {
        let start = Instant::now();
        loop {
            let v = self.in_frame(script);
            if !matches!(v, Value::Null | Value::Bool(false)) {
                return v;
            }
            if start.elapsed() > time {
                let words = self.in_frame("document.body.textContent");
                panic!("{what}: not within {time:?}; the frame says {words}");
            }
            self.listen(Duration::from_millis(200));
        }
    }

    /// Presses a key where the keyboard's focus is, as the browser takes it from a keyboard.
    /// `modifiers`: 1 Alt, 2 Ctrl, 8 Shift.
    pub fn press(&mut self, key: &str, code: u32, modifiers: u32) {
        // the browser gives keys to the focused frame's own target
        let focused = self
            .frame()
            .filter(|_| self.in_frame("document.hasFocus()") == true);
        let s = focused.unwrap_or_else(|| self.main.clone());
        for kind in ["keyDown", "keyUp"] {
            let mut p = json!({"type": kind, "key": key, "code": key, "windowsVirtualKeyCode": code,
                               "modifiers": modifiers});
            if kind == "keyDown" && key == "Enter" {
                p["text"] = json!("\r");
            }
            if key == " " {
                p["code"] = json!("Space");
                if kind == "keyDown" {
                    p["text"] = json!(" ");
                }
            }
            self.send(&s, "Input.dispatchKeyEvent", p);
        }
        self.listen(Duration::from_millis(250));
    }

    /// The accessibility tree of the frame, as `role "name"` lines, what is ignored left out.
    pub fn accessibility(&mut self) -> Vec<String> {
        let s = self.frame().expect("a frame");
        let t = self.send(&s, "Accessibility.getFullAXTree", json!({}));
        t["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["ignored"] != true)
            .map(|n| {
                format!(
                    "{} {}",
                    n["role"]["value"].as_str().unwrap_or_default(),
                    n["name"]["value"]
                )
            })
            .collect()
    }

    /// A PNG of the page, for a person to look at.
    pub fn picture(&mut self, to: &Path) {
        let s = self.main.clone();
        let r = self.send(&s, "Page.captureScreenshot", json!({"format": "png"}));
        std::fs::write(to, base64(r["data"].as_str().unwrap())).unwrap();
    }

    /// Lets the pages save files in `dir`, under the names they give them.
    pub fn downloads(&mut self, dir: &Path) {
        let p = json!({"behavior": "allow", "downloadPath": dir.to_string_lossy()});
        self.send("", "Browser.setDownloadBehavior", p);
    }
}

fn base64(text: &str) -> Vec<u8> {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let (mut out, mut bits, mut held) = (Vec::new(), 0u32, 0);
    for d in text.bytes().map_while(|b| DIGITS.iter().position(|d| *d == b)) {
        bits = bits << 6 | d as u32;
        held += 6;
        if held >= 8 {
            held -= 8;
            out.push((bits >> held) as u8);
        }
    }
    out
}

fn waits(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    matches!(e.kind(), WouldBlock | TimedOut | Interrupted)
}
