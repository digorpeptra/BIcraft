//! A small client of the Chrome DevTools Protocol (its public description,
//! <https://chromedevtools.github.io/devtools-protocol/>) over the WebSocket protocol (RFC 6455):
//! what a test needs to read a page and the frames of other sites in it, press keys there, read
//! their accessibility tree and take a picture.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{ALT, CTRL, Kill, Page, SHIFT};

/// A page of the browser, its frames included.
pub struct Tab {
    r: BufReader<TcpStream>,
    next: u64,
    /// The page's session, then those of the frames of another site, the oldest first.
    main: String,
    frames: Vec<String>,
    /// What the pages asked for and wrote on the console, and the responses that refused something.
    log: Vec<String>,
    _browser: Kill,
}

impl Tab {
    /// The page `url` in a new tab of the browser started on `profile` with
    /// `--remote-debugging-port=0`; what the page saves goes in the profile's folder `downloads`.
    pub fn open(browser: Kill, profile: &Path, url: &str) -> Tab {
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
        // [`Tab::message`] asks whether there is one
        let short = Some(Duration::from_millis(100));
        r.get_ref().set_read_timeout(short).unwrap();
        let mut p = Tab {
            r,
            next: 0,
            main: String::new(),
            frames: Vec::new(),
            log: Vec::new(),
            _browser: browser,
        };
        let to = profile.join("downloads");
        let save = json!({"behavior": "allow", "downloadPath": to.to_string_lossy()});
        p.send("", "Browser.setDownloadBehavior", save);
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
        // a command whose answer nobody waited for
        if let Some(e) = m.get("error") {
            panic!("the browser refused a command: {e}");
        }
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
        let id = self.post(session, method, params);
        self.answer(id, method)
    }

    /// A command sent, its answer not waited for: its id.
    fn post(&mut self, session: &str, method: &str, params: Value) -> u64 {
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
        id
    }

    /// The answer to the command `id`; those before it are read and left.
    fn answer(&mut self, id: u64, method: &str) -> Result<Value, String> {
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

    /// The session of the frame of another site, once there is one.
    fn frame(&self) -> Option<String> {
        self.frames.first().cloned()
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

    fn key(&mut self, session: &str, kind: &str, key: &str, code: u32, modifiers: u8) {
        let mut p = json!({"type": kind, "key": key, "code": key, "windowsVirtualKeyCode": code,
                           "modifiers": modifiers});
        if key == " " {
            p["code"] = json!("Space");
        } else if let [c] = key.as_bytes()
            && c.is_ascii_alphabetic()
        {
            p["code"] = json!(format!("Key{}", key.to_uppercase()));
        }
        // the edit a key stands for is the browser window's part, which DevTools passes by
        let edit = [("a", "selectAll"), ("c", "copy"), ("v", "paste")];
        if let Some((_, edit)) = edit.iter().find(|(k, _)| *k == key)
            && modifiers == CTRL
        {
            p["commands"] = json!([edit]);
        }
        if kind == "keyDown" {
            match key {
                "Enter" => p["text"] = json!("\r"),
                " " => p["text"] = json!(" "),
                _ => {}
            }
        }
        self.post(session, "Input.dispatchKeyEvent", p);
    }

    /// Shows the page in a window of this size.
    pub fn sized(&mut self, (width, height): (f64, f64)) {
        let s = self.main.clone();
        let size = json!({"width": width, "height": height, "deviceScaleFactor": 1, "mobile": false});
        self.send(&s, "Emulation.setDeviceMetricsOverride", size);
    }

    /// Shows the page as a phone held upright does, worked with a finger, and runs `script` in each page
    /// opened from now on, before its own.
    pub fn as_a_phone(&mut self, (width, height): (f64, f64), density: f64, script: &str) {
        let s = self.main.clone();
        let size = json!({"width": width, "height": height, "deviceScaleFactor": density, "mobile": true});
        self.send(&s, "Emulation.setDeviceMetricsOverride", size);
        self.takes_a_finger(true);
        self.send(&s, "Page.enable", json!({}));
        let run = json!({"source": script});
        self.send(&s, "Page.addScriptToEvaluateOnNewDocument", run);
    }

    /// Goes to `url`.
    pub fn go(&mut self, url: &str) {
        let s = self.main.clone();
        self.send(&s, "Page.navigate", json!({"url": url}));
    }

    /// What is on screen, as a PNG in base64.
    pub fn seen(&mut self) -> String {
        let s = self.main.clone();
        let r = self.send(&s, "Page.captureScreenshot", json!({"format": "png"}));
        r["data"].as_str().unwrap().to_string()
    }

    /// What a part of the page shows, as a PNG in base64: its left, its top, its width and its height.
    pub fn part(&mut self, [x, y, width, height]: [f64; 4]) -> String {
        let s = self.main.clone();
        let clip = json!({"x": x, "y": y, "width": width, "height": height, "scale": 1});
        let what = json!({"format": "png", "clip": clip});
        let r = self.send(&s, "Page.captureScreenshot", what);
        r["data"].as_str().unwrap().to_string()
    }

    /// The page as on a system with these settings (`prefers-contrast`, `forced-colors`…).
    pub fn on_a_system(&mut self, settings: &[(&str, &str)]) {
        let s = self.main.clone();
        let all = settings.iter().map(|(k, v)| json!({"name": k, "value": v}));
        let features = json!({"features": all.collect::<Vec<_>>()});
        self.send(&s, "Emulation.setEmulatedMedia", features);
    }

    /// Works the page with a finger instead of a mouse from now on, or no longer.
    pub fn takes_a_finger(&mut self, on: bool) {
        let s = self.main.clone();
        self.send(&s, "Emulation.setTouchEmulationEnabled", json!({"enabled": on}));
    }

    /// Makes the page's own thread `times` slower than the machine.
    pub fn slowed(&mut self, times: u32) {
        let s = self.main.clone();
        self.send(&s, "Emulation.setCPUThrottlingRate", json!({"rate": times}));
    }

    /// Moves, presses or releases the mouse (`mouseMoved`, `mousePressed`, `mouseReleased`), without
    /// waiting for the page: a hand does not.
    pub fn mouse(&mut self, kind: &str, (x, y): (f64, f64)) {
        let s = self.main.clone();
        let mut p = json!({"type": kind, "x": x, "y": y});
        if kind != "mouseMoved" {
            p["button"] = json!("left");
            p["buttons"] = json!(i32::from(kind == "mousePressed"));
            p["clickCount"] = json!(1);
        }
        self.post(&s, "Input.dispatchMouseEvent", p);
    }

    /// Puts a finger down, moves it (`touchStart`, `touchMove`), or lifts it (`touchEnd`), as
    /// [`Tab::mouse`].
    pub fn finger(&mut self, kind: &str, (x, y): (f64, f64)) {
        let s = self.main.clone();
        let points = match kind {
            "touchEnd" => json!([]),
            _ => json!([{"x": x, "y": y}]),
        };
        let p = json!({"type": kind, "touchPoints": points});
        self.post(&s, "Input.dispatchTouchEvent", p);
    }
}

impl Page for Tab {
    fn eval(&mut self, script: &str) -> Value {
        let s = self.main.clone();
        self.eval_in(&s, script).unwrap()
    }

    fn in_frame(&mut self, script: &str) -> Value {
        match self.frame() {
            Some(s) => self.eval_in(&s, script).unwrap_or(Value::Null),
            None => Value::Null,
        }
    }

    /// The keys are pressed and released at once, the modifiers held around them: the page gets them
    /// all before it draws again, as it does when a frame takes longer than the press.
    fn press(&mut self, key: &str, code: u32, modifiers: u8) {
        // the browser gives keys to the focused frame's own target
        let focused = self
            .frame()
            .filter(|_| self.in_frame("document.hasFocus()") == true);
        let s = focused.unwrap_or_else(|| self.main.clone());
        let held = [("Shift", 16, SHIFT), ("Control", 17, CTRL), ("Alt", 18, ALT)];
        let held = held.into_iter().filter(|(_, _, bit)| modifiers & bit != 0);
        let mut now = 0;
        for (name, code, bit) in held.clone() {
            now |= bit;
            self.key(&s, "rawKeyDown", name, code, now);
        }
        self.key(&s, "keyDown", key, code, now);
        self.key(&s, "keyUp", key, code, now);
        for (name, code, bit) in held.rev() {
            now &= !bit;
            self.key(&s, "keyUp", name, code, now);
        }
        self.answer(self.next, "Input.dispatchKeyEvent").unwrap();
    }

    fn click_in_frame(&mut self, x: f64, y: f64) {
        // the page's own target gives the mouse to the frame that is under it
        let at = self.eval(
            "(() => { const r = document.querySelector('iframe').getBoundingClientRect(); return [r.x, r.y] })()",
        );
        let (x, y) = (x + at[0].as_f64().unwrap(), y + at[1].as_f64().unwrap());
        let s = self.main.clone();
        for (kind, held) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
            let button = if kind == "mouseMoved" { "none" } else { "left" };
            let p = json!({"type": kind, "x": x, "y": y, "button": button, "buttons": held, "clickCount": 1});
            self.send(&s, "Input.dispatchMouseEvent", p);
        }
    }

    fn accessibility(&mut self) -> Vec<String> {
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

    fn picture(&mut self, to: &Path) {
        let s = self.main.clone();
        let r = self.send(&s, "Page.captureScreenshot", json!({"format": "png"}));
        std::fs::write(to, base64(r["data"].as_str().unwrap())).unwrap();
    }

    fn hand(&mut self) -> Option<&mut Tab> {
        Some(self)
    }

    fn listen(&mut self, time: Duration) {
        let start = Instant::now();
        while start.elapsed() < time {
            if let Some(m) = self.message() {
                self.take(&m);
            }
        }
    }

    fn log(&self) -> Option<&[String]> {
        Some(&self.log)
    }
}

pub fn base64(text: &str) -> Vec<u8> {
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
