//! The UI control channel in a real browser (docs/webui.md, "Control channel in the browser"):
//! a headless browser loads the browser app from `bicraft-cli view --control` and from
//! `bicraft-cli serve --viewer-control`, and `bicraft-cli ui` drives the page through the server's relay:
//! open a file, run a command, switch the page and the ribbon tab, the palette and a form, and a
//! screenshot of the canvas as the GPU drew it. A last test frames a report in a page of another
//! origin (docs/embedding.md) and renews its token there.
//!
//! Ignored by default: it needs a `bicraft-cli` built with the browser app embedded
//! (`cargo xtask webui`, then `BICRAFT_WEBUI_DIR` at build time) and Firefox or a Chromium
//! browser; no display, no GPU and no driver (docs/ci.md, "The browser tests"). Run it with
//!
//! ```text
//! set BICRAFT_FIREFOX=C:\Program Files\Mozilla Firefox\firefox.exe   # or /usr/bin/firefox
//! set BICRAFT_CHROMIUM=/usr/bin/google-chrome                         # in place of Firefox
//! set BICRAFT_BROWSER_SHOTS=<DIR>                                     # optional: keeps the PNGs
//! cargo test -p bicraft-cli --test browser_control -- --ignored --test-threads 1
//! ```
//!
//! Each test prints a note and passes when the browser or the embedded app is missing, unless
//! `BICRAFT_BROWSER_REQUIRED` is set (CI: a missing part then fails the test). The browser runs
//! headless with a throwaway profile; nothing drives it but the page itself: every action is a
//! control request, never synthetic input.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
use tempdir::TempDir;

mod devtools;
use devtools::{CTRL, Page, SHIFT};
#[path = "browser_control/cdp.rs"]
mod cdp;
#[path = "browser_control/embedding.rs"]
mod embedding;

/// Kills the child when the test ends, even on failure.
struct Kill(Child);

impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../crates/engine/tests/fixtures/layout-oracle/visuals/legacy")
}

/// The browser the tests run.
enum Browser {
    Firefox(PathBuf),
    Chromium(PathBuf),
}

/// `BICRAFT_FIREFOX`, else `BICRAFT_CHROMIUM`; `None` (with a note) without either.
fn installed() -> Option<Browser> {
    let var = |name: &str| {
        let p = PathBuf::from(std::env::var_os(name)?);
        p.is_file().then_some(p)
    };
    let found = var("BICRAFT_FIREFOX")
        .map(Browser::Firefox)
        .or_else(|| var("BICRAFT_CHROMIUM").map(Browser::Chromium));
    if found.is_none() {
        skipped("neither BICRAFT_FIREFOX nor BICRAFT_CHROMIUM names a browser");
    }
    found
}

/// A test that cannot run says why, and fails where the browser tests are required.
fn skipped(why: &str) {
    assert!(
        std::env::var_os("BICRAFT_BROWSER_REQUIRED").is_none(),
        "BICRAFT_BROWSER_REQUIRED: {why}"
    );
    eprintln!("note: {why}; skipped");
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Starts `bicraft ARGS` and waits for a stderr line containing `ready`; `None` (with a note)
/// when the binary has no browser app.
fn spawn(args: &[&str], ready: &str) -> Option<Kill> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_bicraft-cli"))
        .args(args)
        .env_remove("BICRAFT_VIEWER_CONTROL_TOKEN")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let stderr = child.stderr.take().unwrap();
    let child = Kill(child);
    let (tx, rx) = mpsc::channel();
    let ready = ready.to_string();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            eprintln!("[bicraft] {line}");
            if line.contains(&ready) {
                let _ = tx.send(true);
            } else if line.contains("without the browser app") {
                let _ = tx.send(false);
            }
        }
    });
    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(true) => Some(child),
        Ok(false) => {
            skipped("this bicraft has no browser app embedded (BICRAFT_WEBUI_DIR)");
            None
        }
        Err(_) => panic!("bicraft did not start"),
    }
}

/// The headless browser on `url`, with a throwaway profile.
fn browser(which: &Browser, profile: &Path, url: &str) -> Kill {
    std::fs::create_dir_all(profile).unwrap();
    let exe = match which {
        Browser::Firefox(exe) => exe,
        Browser::Chromium(exe) => return chromium(exe, profile, url, &[]),
    };
    std::fs::write(
        profile.join("user.js"),
        [
            r#"user_pref("browser.shell.checkDefaultBrowser", false);"#,
            r#"user_pref("browser.aboutwelcome.enabled", false);"#,
            r#"user_pref("datareporting.policy.dataSubmissionEnabled", false);"#,
            r#"user_pref("toolkit.telemetry.reportingpolicy.firstRun", false);"#,
            r#"user_pref("app.update.disabledForTesting", true);"#,
            r#"user_pref("browser.startup.homepage_override.mstone", "ignore");"#,
            "",
        ]
        .join("\n"),
    )
    .unwrap();
    let child = Command::new(exe)
        .args([
            "-headless",
            "-no-remote",
            "-new-instance",
            "--window-size=1280,800",
            "-profile",
        ])
        .arg(profile)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    Kill(child)
}

/// Headless Chromium, its WebGL drawn on the CPU (SwiftShader) as a machine without a GPU needs.
/// Its sandbox needs rights a container does not give, and the pages are our own.
fn chromium(exe: &Path, profile: &Path, url: &str, more: &[&str]) -> Kill {
    let mut data = std::ffi::OsString::from("--user-data-dir=");
    data.push(profile);
    let child = Command::new(exe)
        .args([
            "--headless=new",
            "--no-sandbox",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-dev-shm-usage",
            "--disable-background-networking",
            "--use-angle=swiftshader",
            "--enable-unsafe-swiftshader",
            "--window-size=1280,800",
            // the port is the browser's choice, written in its profile (`devtools`)
            "--remote-debugging-port=0",
        ])
        .args(more)
        .arg(data)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    Kill(child)
}

/// `bicraft-cli ui ARGS`: the exit code and the reply.
fn ui(args: &[&str]) -> (i32, Value) {
    let out = Command::new(env!("CARGO_BIN_EXE_bicraft-cli"))
        .arg("ui")
        .args(args)
        .env_remove("BICRAFT_CONTROL_TOKEN")
        .env_remove("BICRAFT_CONTROL_FILE")
        .env_remove("BICRAFT_SERVER_TOKEN")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let v = serde_json::from_str(&text).unwrap_or(Value::Null);
    if v.is_null() {
        eprintln!(
            "bicraft-cli ui {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    (out.status.code().unwrap_or(-1), v)
}

/// A driver of one page through `bicraft-cli ui` with the target options `base`.
struct Agent {
    base: Vec<String>,
    shots: PathBuf,
}

impl Agent {
    fn call(&self, method: &str, params: Value) -> Value {
        let p = params.to_string();
        let mut args: Vec<&str> = self.base.iter().map(String::as_str).collect();
        args.extend([method, p.as_str()]);
        let (code, v) = ui(&args);
        eprintln!("{method} {p} -> {}", truncate(&v));
        assert_eq!(code, 0, "{method} {p}: {v}");
        assert_eq!(v["ok"], true, "{method} {p}: {v}");
        v["result"].clone()
    }

    fn fails(&self, method: &str, params: Value) -> String {
        let p = params.to_string();
        let mut args: Vec<&str> = self.base.iter().map(String::as_str).collect();
        args.extend([method, p.as_str()]);
        let (code, v) = ui(&args);
        assert_eq!((code, &v["ok"]), (1, &json!(false)), "{method} {p}: {v}");
        v["error"].as_str().unwrap_or_default().to_string()
    }

    /// Waits until the page is connected and its window idle (the wasm loads first).
    fn wait_ready(&self) {
        let deadline = Instant::now() + Duration::from_secs(180);
        let mut args: Vec<&str> = self.base.iter().map(String::as_str).collect();
        args.extend(["ui.wait", r#"{"timeout": 50}"#]);
        loop {
            let (code, v) = ui(&args);
            if code == 0 && v["ok"] == true {
                return;
            }
            assert!(Instant::now() < deadline, "the page never connected: {v}");
            std::thread::sleep(Duration::from_millis(500));
        }
    }

    /// `ui.screenshot` saved as `name`: a PNG of the canvas, at least `min` pixels wide.
    fn shot(&self, name: &str) -> PathBuf {
        let path = self.shots.join(name);
        let out = path.to_string_lossy().into_owned();
        let mut args: Vec<&str> = self.base.iter().map(String::as_str).collect();
        args.extend(["ui.screenshot", "{}", "--out", out.as_str()]);
        let (code, v) = ui(&args);
        assert_eq!(code, 0, "ui.screenshot: {v}");
        let png = std::fs::read(&path).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "a PNG");
        assert!(v["result"]["width"].as_u64().unwrap() >= 640, "{v}");
        assert!(v["result"]["height"].as_u64().unwrap() >= 400, "{v}");
        eprintln!("screenshot: {} ({} bytes)", path.display(), png.len());
        path
    }
}

fn truncate(v: &Value) -> String {
    let s = v.to_string();
    if s.len() > 300 {
        format!("{}…", &s[..300])
    } else {
        s
    }
}

fn shots_dir(tmp: &TempDir, sub: &str) -> PathBuf {
    let dir = match std::env::var_os("BICRAFT_BROWSER_SHOTS") {
        Some(d) => PathBuf::from(d).join(sub),
        None => tmp.path().join("shots"),
    };
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn page_names(inspect: &Value) -> Vec<String> {
    inspect["pages"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| p.as_str().or_else(|| p["name"].as_str()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// `bicraft-cli view --control`: the page connects to the relay, takes the requests and answers them.
#[test]
#[ignore = "needs a browser and the embedded browser app: BICRAFT_FIREFOX or BICRAFT_CHROMIUM (module docs)"]
fn bicraft_view_in_a_browser() {
    let Some(exe) = installed() else {
        return;
    };
    let tmp = TempDir::new("browser-view");
    let file = tmp.path().join("control-view.json");
    let port = free_port().to_string();
    let pbip = fixture().join("visuals.pbip");
    let Some(_server) = spawn(
        &[
            "view",
            pbip.to_str().unwrap(),
            "--ui",
            "egui",
            "--port",
            &port,
            "--control",
            "--control-file",
            file.to_str().unwrap(),
        ],
        "UI control channel at",
    ) else {
        return;
    };
    let _browser = browser(
        &exe,
        &tmp.path().join("profile"),
        &format!("http://127.0.0.1:{port}/app/"),
    );
    let agent = Agent {
        base: vec!["--control".into(), file.to_string_lossy().into_owned()],
        shots: shots_dir(&tmp, "view"),
    };
    agent.wait_ready();
    let s = agent.call("ui.inspect", json!({}));
    let pages = page_names(&s);
    assert!(pages.len() >= 2, "the fixture's pages: {s}");
    agent.shot("view-1-report.png");
    // a page tab, as its click does (view.interact)
    let second = pages[1].clone();
    let s = agent.call("ui.set", json!({"page": second}));
    assert!(s.to_string().contains(&second), "{s}");
    agent.call("ui.wait", json!({}));
    agent.shot("view-2-page.png");
    // a command: bicraft-cli view runs no engine command, and the page says so
    let why = agent.fails(
        "command",
        json!({"command": "page.add", "params": {"display_name": "X"}}),
    );
    assert!(!why.is_empty());
    // the palette and a form
    let p = agent.call("ui.palette", json!({"open": true, "query": "measure"}));
    assert!(p.to_string().contains("measure"), "{p}");
    agent.shot("view-3-palette.png");
    agent.call("ui.close", json!({"what": "palette"}));
    agent.call("ui.set", json!({"view": "model"}));
    agent.call("ui.wait", json!({}));
    agent.shot("view-4-model.png");
}

/// `bicraft-cli view --control` in Chromium, its page driven through DevTools: real key presses.
/// `None` (with a note) without Chromium or the browser app.
fn pressed_page(tmp: &TempDir) -> Option<(Kill, Kill, Agent, Page)> {
    let Some(exe) = std::env::var_os("BICRAFT_CHROMIUM").map(PathBuf::from) else {
        skipped("BICRAFT_CHROMIUM names no browser: the keys are pressed through its DevTools");
        return None;
    };
    let file = tmp.path().join("control.json");
    let port = free_port().to_string();
    let pbip = fixture().join("visuals.pbip");
    let args = [
        "view",
        pbip.to_str().unwrap(),
        "--ui",
        "egui",
        "--port",
        &port,
        "--control",
        "--control-file",
        file.to_str().unwrap(),
    ];
    let server = spawn(&args, "UI control channel at")?;
    let profile = tmp.path().join("profile");
    let url = format!("http://127.0.0.1:{port}/app/");
    let browser = browser(&Browser::Chromium(exe), &profile, &url);
    let agent = Agent {
        base: vec!["--control".into(), file.to_string_lossy().into_owned()],
        shots: shots_dir(tmp, "keys"),
    };
    agent.wait_ready();
    let mut page = Page::connect(&profile, &url);
    page.eval("document.getElementById('bicraft_canvas').focus()");
    Some((server, browser, agent, page))
}

/// The page's region of what the focus reached.
const SAID: &str = "document.getElementById('bicraft_words_focus').textContent";

/// Presses a key until the focus region says something that contains `words`, at most `n` times.
fn press_until(page: &mut Page, key: (&str, u32, u8), words: &str, n: usize) -> String {
    let mut heard = Vec::new();
    for _ in 0..n {
        let before = page.eval(SAID).as_str().unwrap_or_default().to_string();
        page.press(key.0, key.1, key.2);
        page.until(&format!("{SAID} !== {}", json!(before)));
        let said = page.eval(SAID).as_str().unwrap_or_default().to_string();
        if said.contains(words) {
            return said;
        }
        heard.push(said);
    }
    panic!("{key:?} never said {words:?}: {heard:?}");
}

/// Shift+F10 on a focused visual opens its menu at every press, whatever Chromium's own
/// `contextmenu` event and the time the page takes to draw.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn shift_f10_opens_a_visuals_menu_at_every_press_in_a_browser() {
    let tmp = TempDir::new("browser-menu");
    let Some((_server, _browser, agent, mut page)) = pressed_page(&tmp) else {
        return;
    };
    page.eval("window.menus = 0; addEventListener('contextmenu', () => window.menus++, true); 0");
    press_until(&mut page, ("F6", 117, CTRL), "Report canvas", 12);
    let visual = press_until(&mut page, ("Tab", 9, 0), ", visual", 4);
    let mut opened = 0;
    for _ in 0..20 {
        page.press("F10", 121, SHIFT);
        let deadline = Instant::now() + Duration::from_secs(2);
        // the menu's first item takes the focus
        let mut open = false;
        while !open && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            open = !page.eval(SAID).as_str().unwrap_or_default().contains(", visual");
        }
        if open {
            opened += 1;
            if opened == 1 {
                agent.shot("keys-1-menu.png");
            }
            page.press("Escape", 27, 0);
            page.until(&format!("{SAID}.includes(', visual')"));
        }
    }
    eprintln!(
        "{visual:?}: {opened} menus, {} contextmenu events",
        page.eval("window.menus")
    );
    assert_eq!(opened, 20, "a menu at every press");
}

/// The page's region says, once each, the control the keyboard reached, its section and the
/// dialog it entered, and nothing once the pointer is used.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn the_page_says_what_the_focus_reached_in_a_browser() {
    let tmp = TempDir::new("browser-said");
    let Some((_server, _browser, agent, mut page)) = pressed_page(&tmp) else {
        return;
    };
    assert_eq!(page.eval(SAID), "", "nothing before a key");
    // every text the region takes, as a screen reader hears it
    page.eval(
        "window.said = []; new MutationObserver(() => window.said.push(document.getElementById(
         'bicraft_words_focus').textContent)).observe(document.getElementById(
         'bicraft_words_focus'), {childList: true, characterData: true, subtree: true}); 0",
    );
    press_until(&mut page, ("F6", 117, CTRL), ", ", 1);
    let first = press_until(&mut page, ("F6", 117, CTRL), "Focus: ", 1);
    assert!(first.contains(", button") || first.contains(", tab"), "{first:?}");
    let next = press_until(&mut page, ("Tab", 9, 0), "", 1);
    assert_ne!(next, first);
    agent.call("ui.wait", json!({}));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(page.eval("window.said.length"), 3, "{}", page.eval("window.said"));
    // the shortcuts list, which Shift+? opens when nothing has the focus, is a dialog
    page.press("Escape", 27, 0);
    agent.call("ui.wait", json!({}));
    page.press("?", 191, SHIFT);
    page.until(&format!("{SAID}.includes(', dialog')"));
}

/// The full app's panes as elements of the page, as a screen reader's own keys walk them: headings,
/// lists and buttons once asked for, kept in place when nothing about them changed, whose use is a
/// click on what they stand for.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn the_panes_are_elements_of_the_page_in_a_browser() {
    let tmp = TempDir::new("browser-panes");
    let Some((_server, _browser, agent, mut page)) = pressed_page(&tmp) else {
        return;
    };
    const WINDOW: &str = "document.getElementById('bicraft_words_window')";
    // one button, out of the Tab order, until it is used
    page.until(&format!("{WINDOW}.querySelectorAll('*').length === 1"));
    assert_eq!(
        page.eval(&format!("{WINDOW}.querySelector('button').tabIndex")),
        -1
    );
    page.eval(&format!("{WINDOW}.querySelector('button').click()"));
    page.until(&format!("{WINDOW}.querySelectorAll('h2').length > 4"));
    let headings = page.eval(&format!(
        "[...{WINDOW}.querySelectorAll('h2')].map(e => e.textContent).join('|')"
    ));
    let headings = headings.as_str().unwrap_or_default().to_string();
    for part in ["Ribbon", "Report canvas", "Status bar"] {
        assert!(headings.split('|').any(|h| h == part), "{part}: {headings}");
    }
    assert_ne!(
        page.eval(&format!("{WINDOW}.querySelectorAll('h3 button').length")),
        0
    );
    assert_eq!(page.eval(SAID), "", "nothing is said by itself");
    // "not pressed" is not said of every button
    assert_eq!(
        page.eval(&format!(
            "{WINDOW}.querySelectorAll('h2 ~ [aria-pressed=false]').length"
        )),
        0
    );
    // a visual's button gives it the keyboard, and it is said once, by the region
    page.eval(&format!("{WINDOW}.querySelector('h3 button').click()"));
    page.until(&format!("{SAID}.includes(', visual')"));
    page.until(
        "document.activeElement !== document.body && !document.activeElement.closest('#bicraft_words')",
    );
    page.until(&format!("{WINDOW}.querySelectorAll('table').length === 1"));
    // the second page's tab: its button does what the tab does, and stays the element the reader is on
    page.eval(&format!(
        "window.tab = [...{WINDOW}.querySelectorAll('h2')].find(e => e.textContent === 'Page tabs')
         .nextElementSibling.nextElementSibling; window.tab.focus(); window.tab.click()"
    ));
    page.until("window.tab.getAttribute('aria-pressed') === 'true'");
    assert!(
        page.eval(&format!(
            "{WINDOW}.textContent.includes('Report page: ' + window.tab.textContent)"
        )) == true
    );
    assert_eq!(page.eval("document.activeElement === window.tab"), true);
    agent.shot("keys-2-panes.png");
}

/// `bicraft-cli serve --viewer-control`: the workspace's app page opens a file in a document tab,
/// runs a command on it, switches page and tab, opens the palette and a form; the agent lists its
/// views and addresses the document view.
#[test]
#[ignore = "needs a browser and the embedded browser app: BICRAFT_FIREFOX or BICRAFT_CHROMIUM (module docs)"]
fn bicraft_serve_in_a_browser() {
    let Some(exe) = installed() else {
        return;
    };
    let tmp = TempDir::new("browser-serve");
    let root = tmp.path().join("root");
    copy_dir(&fixture(), &root.join("ws1"));
    let file = tmp.path().join("control-serve.json");
    let port = free_port();
    let listen = format!("127.0.0.1:{port}");
    let origin = format!("http://127.0.0.1:{port}");
    let Some(_server) = spawn(
        &[
            "serve",
            "--root",
            root.to_str().unwrap(),
            "--listen",
            &listen,
            "--allow-origin",
            &origin,
            "--viewer-control",
            "--viewer-control-file",
            file.to_str().unwrap(),
            "--drain-on-stdin-close",
        ],
        "UI control channel relayed",
    ) else {
        return;
    };
    let token: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(token["kind"], "serve");
    let _browser = browser(
        &exe,
        &tmp.path().join("profile"),
        &format!("{origin}/w/ws1/view/app/"),
    );
    let agent = Agent {
        base: vec![
            "--control".into(),
            file.to_string_lossy().into_owned(),
            "--workspace".into(),
            "ws1".into(),
        ],
        shots: shots_dir(&tmp, "serve"),
    };
    agent.wait_ready();
    agent.shot("serve-1-start.png");
    // open a workspace file: a document tab of its own (a document view on the server)
    agent.call("app.open", json!({"path": "visuals.pbip"}));
    agent.call("ui.wait", json!({}));
    let s = agent.call("ui.inspect", json!({}));
    let pages = page_names(&s);
    assert!(pages.len() >= 2, "{s}");
    agent.shot("serve-2-open.png");
    // a command on that document's own session, as its button runs it
    agent.call(
        "command",
        json!({"command": "page.add", "params": {"display_name": "From the agent"}}),
    );
    agent.call("ui.wait", json!({}));
    let s = agent.call("ui.set", json!({"page": "From the agent"}));
    assert!(
        page_names(&s).iter().any(|p| p.contains("From the agent"))
            || s.to_string().contains("From the agent"),
        "{s}"
    );
    agent.shot("serve-3-command.png");
    // the agent's views: the page and the document view it opened
    let (code, views) = ui(&[
        "--control",
        file.to_str().unwrap(),
        "--workspace",
        "ws1",
        "server.views",
    ]);
    assert_eq!(code, 0, "{views}");
    let page = views["result"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["connected"] == true)
        .unwrap_or_else(|| panic!("a connected page: {views}"))
        .clone();
    let doc = page["docs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|d| d["file"] == "visuals.pbip")
        .unwrap_or_else(|| panic!("the document view: {views}"))["view"]
        .as_str()
        .unwrap()
        .to_string();
    // switch to the page's own tab, then address the document view: its tab comes back
    agent.call("ui.set", json!({"doc": 0}));
    let by_view = Agent {
        base: [agent.base.clone(), vec!["--view-id".into(), doc]].concat(),
        shots: agent.shots.clone(),
    };
    let s = by_view.call("ui.inspect", json!({}));
    assert!(s.to_string().contains("visuals.pbip"), "{s}");
    // the palette, a form, the ribbon's Model tab
    let p = agent.call("ui.palette", json!({"open": true, "query": "measure"}));
    assert!(p.to_string().contains("measure"), "{p}");
    agent.shot("serve-4-palette.png");
    agent.call("ui.close", json!({"what": "palette"}));
    agent.call("ui.form.open", json!({"command": "measure.add"}));
    agent.shot("serve-5-form.png");
    agent.call("ui.close", json!({"what": "form"}));
    agent.call("ui.set", json!({"view": "model"}));
    agent.call("ui.wait", json!({}));
    agent.shot("serve-6-model.png");
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let dst = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &dst);
        } else {
            std::fs::copy(e.path(), dst).unwrap();
        }
    }
}

/// One HTTP request's first line and body.
fn read_request(c: &mut std::net::TcpStream) -> Option<(String, String)> {
    c.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut r = BufReader::new(c);
    let mut first = String::new();
    r.read_line(&mut first).ok()?;
    let mut length = 0usize;
    loop {
        let mut line = String::new();
        r.read_line(&mut line).ok()?;
        let line = line.trim().to_ascii_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(n) = line.strip_prefix("content-length:") {
            length = n.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length.min(4096)];
    r.read_exact(&mut body).ok()?;
    Some((first, String::from_utf8_lossy(&body).into_owned()))
}

/// `bicraft-cli serve token embed` for `file` of workspace `ws1`.
fn embed_token(secret: &Path, file: &str) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_bicraft-cli"))
        .args(["serve", "token", "embed", "--workspace", "ws1", "--file", file])
        .arg("--secret-file")
        .arg(secret)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A report framed by a page of another origin: the app starts in the frame, takes the token its
/// address holds, and answers its parent page, which hands it a new token for the same report
/// (accepted) and one for another report (refused). The frame answers only once it runs, so this
/// also says that the framing rule, the bundle and the drawing's start hold in a real browser.
#[test]
#[ignore = "needs a browser and the embedded browser app: BICRAFT_FIREFOX or BICRAFT_CHROMIUM (module docs)"]
fn a_report_framed_by_another_site_in_a_browser() {
    let Some(exe) = installed() else {
        return;
    };
    let tmp = TempDir::new("browser-embed");
    let root = tmp.path().join("root");
    copy_dir(&fixture(), &root.join("ws1"));
    let secret = tmp.path().join("embed.secret");
    std::fs::write(&secret, "the browser test's embed secret, long enough to sign").unwrap();
    let tokens = tmp.path().join("tokens.json");
    let hash = "0".repeat(64);
    std::fs::write(&tokens, json!([{"name": "owner", "sha256": hash}]).to_string()).unwrap();
    let host = TcpListener::bind("127.0.0.1:0").unwrap();
    let site = format!("http://127.0.0.1:{}", host.local_addr().unwrap().port());
    let listen = format!("127.0.0.1:{}", free_port());
    let Some(_server) = spawn(
        &[
            "serve",
            "--root",
            root.to_str().unwrap(),
            "--listen",
            &listen,
            "--api-tokens",
            tokens.to_str().unwrap(),
            "--owner-grant",
            "token:owner=ws1",
            "--embed-origin",
            &site,
            "--embed-secret-file",
            secret.to_str().unwrap(),
            "--drain-on-stdin-close",
        ],
        &listen,
    ) else {
        return;
    };
    let [first, same, other] =
        ["visuals.pbip", "visuals.pbip", "other.pbip"].map(|f| embed_token(&secret, f));
    // the parent page asks until the frame answers, and reports each answer
    let page = format!(
        r##"<!doctype html><meta charset="utf-8"><title>host</title>
<iframe id="f" title="report" style="width:1000px;height:700px" src="http://{listen}/w/ws1/view/embed/#token={first}"></iframe>
<script>
const tokens = ["{same}", "{other}"];
let n = 0;
const ask = () => n < tokens.length && document.getElementById("f").contentWindow.postMessage(
  {{type: "bicraft-embed-token", token: tokens[n]}}, "http://{listen}");
const timer = setInterval(ask, 500);
addEventListener("message", (e) => {{
  if (e.origin !== "http://{listen}" || n >= tokens.length) return;
  n += 1;
  fetch("/answer", {{method: "POST", body: JSON.stringify(e.data)}}).then(ask);
}});
</script>"##
    );
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for c in host.incoming() {
            let Ok(mut c) = c else { break };
            let Some((first, body)) = read_request(&mut c) else {
                continue;
            };
            let answer = if first.starts_with("POST") {
                if tx.send(body).is_err() {
                    break;
                }
                ""
            } else {
                page.as_str()
            };
            let _ = write!(
                c,
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                answer.len()
            );
        }
    });
    let _browser = browser(&exe, &tmp.path().join("profile"), &site);
    let answer = || -> Value {
        let text = rx
            .recv_timeout(Duration::from_secs(180))
            .expect("the frame never answered its parent page");
        serde_json::from_str(&text).unwrap()
    };
    let renewed = answer();
    assert_eq!(renewed["type"], "bicraft-embed-token-result", "{renewed}");
    assert_eq!(renewed["accepted"], true, "{renewed}");
    let refused = answer();
    assert_eq!(refused["accepted"], false, "{refused}");
}
