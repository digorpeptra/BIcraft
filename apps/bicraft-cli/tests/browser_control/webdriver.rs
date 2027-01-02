//! A small client of WebDriver (<https://www.w3.org/TR/webdriver2/>), the protocol Firefox answers
//! through `geckodriver` and WebKit through `WebKitWebDriver` (Safari through `safaridriver`): what a
//! test needs to read a page and the frame of another site in it, press keys there, read the roles
//! and names a screen reader is given and take a picture. JSON over HTTP on a loopback port.
//! Role: check accessibility

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::embedding::http;
use super::{ALT, CTRL, Kill, Page, SHIFT, cdp, free_port};

/// The browser a session starts.
pub enum Kind {
    /// The browser's own executable.
    Firefox(PathBuf),
    /// What the driver finds by itself.
    WebKit,
}

pub struct Session {
    at: String,
    path: String,
    // killed after the session has ended, which is what closes the browser
    _driver: Kill,
}

impl Session {
    /// `driver` started on a port of its own, and its browser on `url`. What the browser keeps goes
    /// under `profile`, what the pages save in its folder `downloads`.
    pub fn open(kind: &Kind, driver: &Path, profile: &Path, url: &str) -> Session {
        let downloads = profile.join("downloads");
        let port = free_port();
        let mut run = Command::new(driver);
        let wanted = match kind {
            Kind::Firefox(exe) => {
                run.arg("--port")
                    .arg(port.to_string())
                    .arg("--profile-root")
                    .arg(profile);
                // (without a graphics card Firefox has no WebGL 2 headless: in a window, under `xvfb-run`, it has)
                let windowed = std::env::var_os("BICRAFT_FIREFOX_WINDOW").is_some();
                let args: &[&str] = if windowed { &[] } else { &["-headless"] };
                json!({"moz:firefoxOptions": {
                    "binary": exe,
                    "args": args,
                    "prefs": {
                        "browser.download.folderList": 2,
                        "browser.download.dir": downloads,
                        // (a test opens windows side by side)
                        "dom.disable_open_during_load": false,
                    },
                }})
            }
            Kind::WebKit => {
                if cfg!(target_os = "linux") {
                    // GTK's own way to name the folder of the downloads
                    let config = profile.join("config");
                    std::fs::create_dir_all(&config).unwrap();
                    let dirs = format!("XDG_DOWNLOAD_DIR=\"{}\"\n", downloads.display());
                    std::fs::write(config.join("user-dirs.dirs"), dirs).unwrap();
                    run.env("XDG_CONFIG_HOME", config)
                        .env("XDG_DATA_HOME", profile.join("data"))
                        .env("XDG_CACHE_HOME", profile.join("cache"))
                        .env("LANGUAGE", "en_US");
                    run.arg(format!("--port={port}"));
                } else {
                    run.arg("--port").arg(port.to_string());
                }
                json!({})
            }
        };
        let child = run
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut s = Session {
            at: format!("127.0.0.1:{port}"),
            path: String::new(),
            _driver: Kill(child),
        };
        let start = Instant::now();
        while TcpStream::connect(&s.at).is_err() {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the driver did not start"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let asked = json!({"capabilities": {"alwaysMatch": wanted}});
        let made = s
            .ask("POST", "/session", &asked)
            .unwrap_or_else(|e| panic!("the driver starts no browser: {e}"));
        s.path = format!("/session/{}", made["sessionId"].as_str().unwrap());
        s.send(
            "POST",
            "/window/rect",
            json!({"x": 0, "y": 0, "width": 1280, "height": 900}),
        );
        s.send("POST", "/url", json!({"url": url}));
        s
    }

    fn ask(&self, method: &str, path: &str, body: &Value) -> Result<Value, String> {
        let body = if method == "POST" {
            body.to_string()
        } else {
            String::new()
        };
        let head = "Content-Type: application/json\r\n";
        let (status, _, answer) = http(&self.at, method, &format!("{}{path}", self.path), head, &body);
        let mut answer: Value = serde_json::from_str(&answer).unwrap_or(Value::Null);
        match status {
            200 => Ok(answer["value"].take()),
            _ => Err(format!("{status} {}", answer["value"])),
        }
    }

    fn send(&self, method: &str, path: &str, body: Value) -> Value {
        self.ask(method, path, &body)
            .unwrap_or_else(|e| panic!("{path} {body}: {e}"))
    }

    fn script(&self, script: &str) -> Result<Value, String> {
        let body = json!({"script": format!("return ({script});"), "args": []});
        self.ask("POST", "/execute/sync", &body)
    }

    /// What `f` gives in the page's first frame; an error while there is none.
    fn framed<T>(&self, f: impl FnOnce(&Session) -> Result<T, String>) -> Result<T, String> {
        self.ask("POST", "/frame", &json!({"id": 0}))?;
        let r = f(self);
        self.send("POST", "/frame", json!({"id": null}));
        r
    }

    /// The frame's elements that have a role, as `role "name"` lines.
    fn roles(&self) -> Result<Vec<String>, String> {
        self.framed(|s| {
            let all = json!({"using": "css selector", "value": "[role], #bicraft_words *"});
            let found = s.ask("POST", "/elements", &all)?;
            let ids = found.as_array().into_iter().flatten();
            ids.filter_map(|e| e.as_object()?.values().next()?.as_str())
                .map(|id| {
                    let of = |what: &str| s.ask("GET", &format!("/element/{id}/{what}"), &Value::Null);
                    let role = of("computedrole")?;
                    let mut name = of("computedlabel")?;
                    // WebKit names a cell by nothing: a reader reads what is in it
                    if name == "" && matches!(role.as_str(), Some("cell" | "columnheader")) {
                        name = of("property/textContent")?;
                    }
                    Ok(format!("{} {name}", role.as_str().unwrap_or_default()))
                })
                .collect()
        })
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // no request that can panic: the test may be failing already
        if let Ok(mut c) = TcpStream::connect(&self.at) {
            use std::io::{Read as _, Write as _};
            let _ = c.set_read_timeout(Some(Duration::from_secs(20)));
            let _ = write!(
                c,
                "DELETE {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: 0\r\n\r\n",
                self.path, self.at
            );
            let _ = c.read_to_end(&mut Vec::new());
        }
    }
}

/// The key as WebDriver writes it: a character, or a code point of its own for a named key.
fn code_point(key: &str) -> String {
    match key {
        "Tab" => '\u{e004}',
        "Enter" => '\u{e007}',
        "Escape" => '\u{e00c}',
        "ArrowRight" => '\u{e014}',
        "ArrowDown" => '\u{e015}',
        "F6" => '\u{e036}',
        "F10" => '\u{e03a}',
        k if k.chars().count() == 1 => return k.to_string(),
        k => panic!("{k}: a key no test pressed yet"),
    }
    .to_string()
}

impl Page for Session {
    fn eval(&mut self, script: &str) -> Value {
        self.script(script).unwrap_or_else(|e| panic!("{script}: {e}"))
    }

    fn in_frame(&mut self, script: &str) -> Value {
        self.framed(|s| s.script(script)).unwrap_or(Value::Null)
    }

    fn press(&mut self, key: &str, _code: u32, modifiers: u8) {
        let held = [(SHIFT, '\u{e008}'), (CTRL, '\u{e009}'), (ALT, '\u{e00a}')];
        let held = held
            .iter()
            .filter(|(bit, _)| modifiers & bit != 0)
            .map(|(_, c)| c.to_string());
        let keys: Vec<String> = held.chain([code_point(key)]).collect();
        let step = |kind: &str, k: &String| json!({"type": kind, "value": k});
        let steps: Vec<Value> = keys
            .iter()
            .map(|k| step("keyDown", k))
            .chain(keys.iter().rev().map(|k| step("keyUp", k)))
            .collect();
        let steps = json!({"actions": [{"type": "key", "id": "keys", "actions": steps}]});
        // the driver gives keys to the frame it is told to look at
        if self.in_frame("document.hasFocus()") == true {
            self.framed(|s| s.ask("POST", "/actions", &steps)).unwrap();
        } else {
            self.send("POST", "/actions", steps);
        }
    }

    fn click_in_frame(&mut self, x: f64, y: f64) {
        let mouse = json!([
            {"type": "pointerMove", "duration": 0, "origin": "viewport", "x": x.round(), "y": y.round()},
            {"type": "pointerDown", "button": 0},
            {"type": "pointerUp", "button": 0},
        ]);
        let steps = json!({"actions": [{"type": "pointer", "id": "mouse",
                                        "parameters": {"pointerType": "mouse"}, "actions": mouse}]});
        self.framed(|s| s.ask("POST", "/actions", &steps)).unwrap();
    }

    fn accessibility(&mut self) -> Vec<String> {
        // the report in words is written again when it changes, and its elements are others then
        let start = Instant::now();
        loop {
            match self.roles() {
                Ok(all) => return all,
                Err(e) => assert!(
                    e.contains("stale") && start.elapsed() < Duration::from_secs(30),
                    "{e}"
                ),
            }
        }
    }

    fn picture(&mut self, to: &Path) {
        let png = self.send("GET", "/screenshot", Value::Null);
        std::fs::write(to, cdp::base64(png.as_str().unwrap())).unwrap();
    }

    fn close_others(&mut self) {
        let mine = self.send("GET", "/window", Value::Null);
        let all = self.send("GET", "/window/handles", Value::Null);
        for w in all.as_array().unwrap().iter().filter(|w| **w != mine) {
            self.send("POST", "/window", json!({"handle": w}));
            self.send("DELETE", "/window", Value::Null);
        }
        self.send("POST", "/window", json!({"handle": mine}));
    }

    fn listen(&mut self, time: Duration) {
        std::thread::sleep(time);
    }
}
