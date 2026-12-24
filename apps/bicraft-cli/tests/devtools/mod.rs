//! The keys and the page's elements of a headless Chromium, through the browser's own DevTools
//! protocol (<https://chromedevtools.github.io/devtools-protocol/>): real key presses, which a
//! control request cannot make, and what a script reads in the page. A WebSocket client of what
//! that needs: one connection to a loopback port, text messages (RFC 6455).
//! Role: check accessibility

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const SHIFT: u8 = 8;
pub const CTRL: u8 = 2;

pub struct Page {
    out: TcpStream,
    from: BufReader<TcpStream>,
    id: u64,
}

impl Page {
    /// The page whose address starts with `url`, in the Chromium that keeps `profile` (started with
    /// `--remote-debugging-port=0`, whose port it writes there).
    pub fn connect(profile: &Path, url: &str) -> Page {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(p) = Page::try_connect(profile, url) {
                return p;
            }
            assert!(Instant::now() < deadline, "no DevTools page at {url}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn try_connect(profile: &Path, url: &str) -> Option<Page> {
        let port = std::fs::read_to_string(profile.join("DevToolsActivePort")).ok()?;
        let host = format!("127.0.0.1:{}", port.lines().next()?);
        let mut c = TcpStream::connect(&host).ok()?;
        c.set_read_timeout(Some(Duration::from_secs(60))).ok()?;
        write!(
            c,
            "GET /json/list HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n"
        )
        .ok()?;
        let mut from = BufReader::new(c);
        let length = headers(&mut from)?;
        let mut body = vec![0; length];
        from.read_exact(&mut body).ok()?;
        let pages: Value = serde_json::from_slice(&body).ok()?;
        let socket = pages
            .as_array()?
            .iter()
            .find(|p| p["url"].as_str().is_some_and(|u| u.starts_with(url)))?["webSocketDebuggerUrl"]
            .as_str()?
            .to_string();
        let path = socket.split_once(&host)?.1;
        let mut out = TcpStream::connect(&host).ok()?;
        out.set_read_timeout(Some(Duration::from_secs(60))).ok()?;
        write!(
            out,
            "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\nSec-WebSocket-Version: 13\r\n\r\n"
        )
        .ok()?;
        let mut from = BufReader::new(out.try_clone().ok()?);
        headers(&mut from)?;
        Some(Page { out, from, id: 0 })
    }

    fn call(&mut self, method: &str, params: Value) -> Value {
        self.send(method, params);
        self.answer(self.id)
    }

    fn send(&mut self, method: &str, params: Value) {
        self.id += 1;
        let text = json!({"id": self.id, "method": method, "params": params}).to_string();
        let mut frame = vec![0x81];
        match text.len() {
            n if n < 126 => frame.push(0x80 | n as u8),
            n => {
                frame.push(0x80 | 126);
                frame.extend(u16::try_from(n).expect("a short request").to_be_bytes());
            }
        }
        // a client's frame is masked; a mask of zeros leaves the text as it is
        frame.extend([0; 4]);
        frame.extend(text.as_bytes());
        self.out.write_all(&frame).unwrap();
    }

    /// The answer to request `id`; those before it are read and left.
    fn answer(&mut self, id: u64) -> Value {
        loop {
            let reply: Value = serde_json::from_slice(&self.message()).unwrap();
            assert!(reply["error"].is_null(), "{reply}");
            if reply["id"] == id {
                return reply["result"].clone();
            }
        }
    }

    /// The next message, its frames joined.
    fn message(&mut self) -> Vec<u8> {
        let mut all = Vec::new();
        loop {
            let mut head = [0; 2];
            self.from.read_exact(&mut head).unwrap();
            let length = match head[1] & 0x7f {
                126 => {
                    let mut n = [0; 2];
                    self.from.read_exact(&mut n).unwrap();
                    u64::from(u16::from_be_bytes(n))
                }
                127 => {
                    let mut n = [0; 8];
                    self.from.read_exact(&mut n).unwrap();
                    u64::from_be_bytes(n)
                }
                n => u64::from(n),
            };
            let mut part = vec![0; usize::try_from(length).unwrap()];
            self.from.read_exact(&mut part).unwrap();
            // a ping or a pong is not part of a message
            if head[0] & 0x08 == 0 {
                all.extend(part);
                if head[0] & 0x80 != 0 {
                    return all;
                }
            }
        }
    }

    /// The value of `script` in the page.
    pub fn eval(&mut self, script: &str) -> Value {
        let r = self.call(
            "Runtime.evaluate",
            json!({"expression": script, "returnByValue": true}),
        );
        assert!(r["exceptionDetails"].is_null(), "{script}: {r}");
        r["result"]["value"].clone()
    }

    /// A key pressed and released at once, with the modifiers held around it: the page gets them all
    /// before it draws again, as it does when a frame takes longer than the press.
    pub fn press(&mut self, key: &str, code: u32, modifiers: u8) {
        let held = [("Shift", 16, SHIFT), ("Control", 17, CTRL)];
        let mut now = 0;
        for (name, code, bit) in held {
            if modifiers & bit != 0 {
                now |= bit;
                self.key("rawKeyDown", name, code, now);
            }
        }
        self.key("rawKeyDown", key, code, now);
        self.key("keyUp", key, code, now);
        for (name, code, bit) in held.into_iter().rev() {
            if modifiers & bit != 0 {
                now &= !bit;
                self.key("keyUp", name, code, now);
            }
        }
        self.answer(self.id);
    }

    fn key(&mut self, kind: &str, key: &str, code: u32, modifiers: u8) {
        self.send(
            "Input.dispatchKeyEvent",
            json!({"type": kind, "key": key, "code": key, "windowsVirtualKeyCode": code,
                   "modifiers": modifiers}),
        );
    }

    /// Waits until `script` is true in the page.
    pub fn until(&mut self, script: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.eval(script) != true {
            if Instant::now() >= deadline {
                let words = self.eval("document.getElementById('bicraft_words').innerText");
                panic!("never true: {script}\nthe page's words: {words}");
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Reads an answer's first line and headers: the length of its body.
fn headers(from: &mut impl BufRead) -> Option<usize> {
    let mut length = 0;
    loop {
        let mut line = String::new();
        if from.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim().to_ascii_lowercase();
        if line.is_empty() {
            return Some(length);
        }
        if let Some(n) = line.strip_prefix("content-length:") {
            length = n.trim().parse().ok()?;
        }
    }
}
