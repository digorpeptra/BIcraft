//! The UI control channel in a real browser (docs/dev/interface.md, "Control channel in the browser"):
//! a headless browser loads the browser app from `bicraft-cli view --control` and from
//! `bicraft-cli serve --viewer-control`, and `bicraft-cli ui` drives the page through the server's relay:
//! open a file, run a command, switch the page and the ribbon tab, the palette and a form, and a
//! screenshot of the canvas as the GPU drew it. Others press keys in the page, and one frames a report in a page of another
//! origin (docs/dev/embedding.md) and renews its token there.
//!
//! Ignored by default: it needs a `bicraft-cli` built with the browser app embedded
//! (`cargo xtask webui`, then `BICRAFT_WEBUI_DIR` at build time) and a browser: Chromium, Firefox or
//! WebKit, each test once in each (docs/dev/checks.md, "The browser tests"). No GPU, and no display but for
//! WebKit. Run it with
//!
//! ```text
//! set BICRAFT_CHROMIUM=/usr/bin/google-chrome
//! set BICRAFT_FIREFOX=C:\Program Files\Mozilla Firefox\firefox.exe   # or /usr/bin/firefox
//! set BICRAFT_GECKODRIVER=/usr/bin/geckodriver                        # for the keys and the frames in Firefox
//! set BICRAFT_WEBKIT_DRIVER=/usr/bin/WebKitWebDriver                  # or /usr/bin/safaridriver
//! set BICRAFT_BROWSER_SHOTS=<DIR>                                     # optional: keeps the PNGs
//! cargo test -p bicraft-cli --test browser_control -- --ignored --test-threads 1
//! ```
//!
//! `chromium::`, `firefox::` or `webkit::` after `--ignored` runs one browser's. Each test prints a
//! note and passes when its browser or the embedded app is missing, unless `BICRAFT_BROWSER_REQUIRED`
//! is set (CI): to the browsers that must be there (`chromium,firefox`), or to `1` for all three. The
//! browser runs with a throwaway profile. The control channel's tests act through control requests
//! alone; the others press keys through the browser's own protocol ([`Page`]).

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

#[path = "browser_control/cdp.rs"]
mod cdp;
#[path = "browser_control/clicks.rs"]
mod clicks;
#[path = "browser_control/day.rs"]
mod day;
#[path = "browser_control/editors.rs"]
mod editors;
#[path = "browser_control/embedding.rs"]
mod embedding;
#[path = "browser_control/figures.rs"]
mod figures;
#[path = "browser_control/gestures.rs"]
mod gestures;
#[path = "browser_control/html_page.rs"]
mod html_page;
#[path = "browser_control/logins.rs"]
mod logins;
#[path = "browser_control/phone_opens.rs"]
mod phone_opens;
#[path = "browser_control/tabs.rs"]
mod tabs;
#[path = "browser_control/webdriver.rs"]
mod webdriver;

/// Each test once in each browser.
macro_rules! in_each_browser {
    ($($browser:ident $which:ident),*; $tests:tt) => {
        $(in_each_browser!(@one $browser $which $tests);)*
    };
    (@one $browser:ident $which:ident {$($test:ident),* ; $($embedded:ident),* $(,)?}) => {
        mod $browser {
            $(#[test]
            #[ignore = "needs this browser and the embedded browser app (module docs)"]
            fn $test() {
                super::$test(super::Which::$which);
            })*
            $(#[test]
            #[ignore = "needs this browser and the embedded browser app (module docs)"]
            fn $embedded() {
                super::embedding::$embedded(super::Which::$which);
            })*
        }
    };
}

in_each_browser!(chromium Chromium, firefox Firefox, webkit WebKit; {
    bicraft_view_in_a_browser,
    bicraft_serve_in_a_browser,
    a_report_framed_by_another_site_in_a_browser,
    the_html_page_by_clicks,
    the_html_page_reads_in_every_contrast,
    the_performance_analyzer_times_the_pages_drawing,
    shift_f10_opens_a_visuals_menu_at_every_press_in_a_browser,
    the_page_says_what_the_focus_reached_in_a_browser,
    the_panes_are_elements_of_the_page_in_a_browser,
    the_app_has_its_keys_before_the_browser,
    text_goes_through_the_clipboard_both_ways,
    two_editors_for_a_day,
    a_page_open_for_days,
    documents_nobody_looks_at,
    six_windows_side_by_side,
    what_is_done_while_a_file_opens_again,
    the_page_by_gesture,
    a_frames_figures_are_the_engines_under_each_role,
    the_first_click_counts,
    a_phone_reads_the_page_before_the_app_is_there,
    a_page_left_open_says_that_its_login_ended,
    a_page_left_open_behind_a_sign_in_proxy_says_that_the_session_ended,
    an_owner_makes_and_ends_an_embed_token_in_a_browser;
    the_guides_page_embeds_a_report,
    a_site_that_is_not_allowed_shows_nothing,
    two_replicas_show_each_reader_its_rows,
    two_readers_in_two_languages_read_one_report,
    the_pages_of_a_server_speak_their_readers_language,
    a_frame_exports_what_its_token_allows,
    a_frame_waits_for_room_on_the_server,
    a_frame_is_worked_by_keyboard_alone,
    a_frame_wakes_a_workspace_that_sleeps,
});

const CTRL: u8 = 2;
const SHIFT: u8 = 8;
const ALT: u8 = 1;

/// A page as the browser's own protocol shows and works it: DevTools for Chromium
/// ([`cdp::Tab`]), WebDriver for the others ([`webdriver::Session`]). The browser ends with it.
trait Page {
    /// The value of an expression in the page.
    fn eval(&mut self, script: &str) -> Value;

    /// The value of an expression in the page's frame; null while there is none or it loads.
    fn in_frame(&mut self, script: &str) -> Value;

    /// Presses a key where the keyboard's focus is, as the browser takes it from a keyboard. `code`:
    /// its `keyCode`; `modifiers`: [`ALT`], [`CTRL`], [`SHIFT`].
    fn press(&mut self, key: &str, code: u32, modifiers: u8);

    /// Clicks the left button of the mouse at a point of the page's frame, in the frame's pixels.
    fn click_in_frame(&mut self, x: f64, y: f64);

    /// What the frame gives a screen reader, as `role "name"` lines.
    fn accessibility(&mut self) -> Vec<String>;

    /// A PNG of the page, for a person to look at.
    fn picture(&mut self, to: &Path);

    /// Closes the tabs the browser opened beside the page's, as a person does to come back to it.
    fn close_others(&mut self) {}

    /// The page as a mouse and a finger work it, where the protocol sends them without waiting for
    /// the page to answer; `None` elsewhere.
    fn hand(&mut self) -> Option<&mut cdp::Tab> {
        None
    }

    /// Lets the page run for `time`.
    fn listen(&mut self, time: Duration);

    /// What the browser said of the page's requests and errors, where its protocol tells.
    fn log(&self) -> Option<&[String]> {
        None
    }

    /// Waits until `script`, in the frame, gives something true; its value.
    fn wait_in_frame(&mut self, what: &str, script: &str, time: Duration) -> Value {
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

    /// Waits until `script` is true in the page.
    fn until(&mut self, script: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while self.eval(script) != true {
            if Instant::now() >= deadline {
                let words = self.eval("document.getElementById('bicraft_words')?.innerText");
                panic!("never true: {script}\nthe page's words: {words}");
            }
            self.listen(Duration::from_millis(50));
        }
    }
}

/// The `bicraft-cli` under test: the one built with it, or `BICRAFT_BROWSER_CLI` (an earlier release,
/// measured by the same gestures).
fn cli() -> PathBuf {
    std::env::var_os("BICRAFT_BROWSER_CLI")
        .map_or_else(|| env!("CARGO_BIN_EXE_bicraft-cli").into(), PathBuf::from)
}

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

#[derive(Clone, Copy, PartialEq)]
enum Which {
    Chromium,
    Firefox,
    WebKit,
}

/// A browser the tests run.
enum Browser {
    Chromium(PathBuf),
    /// Firefox alone, which shows a page and takes no key.
    Firefox(PathBuf),
    /// A browser and its WebDriver.
    Driven(webdriver::Kind, PathBuf),
}

impl Browser {
    /// The browser on `url`, its page driven. What the browser keeps goes in `profile`, what the
    /// page saves in its folder `downloads`.
    fn open(&self, profile: &Path, url: &str) -> Box<dyn Page> {
        std::fs::create_dir_all(profile.join("downloads")).unwrap();
        match self {
            Browser::Chromium(exe) => {
                // (a test opens windows side by side)
                let more = [
                    "--lang=en-US",
                    "--force-renderer-accessibility",
                    "--disable-popup-blocking",
                ];
                let browser = chromium(exe, profile, "about:blank", &more);
                Box::new(cdp::Tab::open(browser, profile, url))
            }
            Browser::Driven(kind, driver) => Box::new(webdriver::Session::open(kind, driver, profile, url)),
            Browser::Firefox(_) => unreachable!("`driven` gives none"),
        }
    }
}

/// The browser `which` as the variables of the module docs name it; `None` (with a note) without.
fn installed(which: Which) -> Option<Browser> {
    let var = |name: &str| {
        let p = PathBuf::from(std::env::var_os(name)?);
        p.is_file().then_some(p)
    };
    let (found, name) = match which {
        Which::Chromium => (var("BICRAFT_CHROMIUM").map(Browser::Chromium), "BICRAFT_CHROMIUM"),
        Which::Firefox => {
            let found = var("BICRAFT_FIREFOX").map(|exe| match var("BICRAFT_GECKODRIVER") {
                Some(driver) => Browser::Driven(webdriver::Kind::Firefox(exe), driver),
                None => Browser::Firefox(exe),
            });
            (found, "BICRAFT_FIREFOX")
        }
        Which::WebKit => {
            let driver = var("BICRAFT_WEBKIT_DRIVER");
            let found = driver.map(|d| Browser::Driven(webdriver::Kind::WebKit, d));
            (found, "BICRAFT_WEBKIT_DRIVER")
        }
    };
    if found.is_none() {
        missing(which, &format!("{name} names no program"));
    }
    found
}

/// The browser `which` when its pages can be read and worked; `None` (with a note) otherwise.
fn driven(which: Which) -> Option<Browser> {
    let found = installed(which)?;
    if matches!(found, Browser::Firefox(_)) {
        missing(which, "BICRAFT_GECKODRIVER names no program");
        return None;
    }
    Some(found)
}

/// A browser that is not there: a note, or a failure where it is required.
fn missing(which: Which, why: &str) {
    let name = match which {
        Which::Chromium => "chromium",
        Which::Firefox => "firefox",
        Which::WebKit => "webkit",
    };
    let required = std::env::var("BICRAFT_BROWSER_REQUIRED").unwrap_or_default();
    let mut required = required.split(',').map(str::trim);
    assert!(
        !required.any(|r| r == "1" || r == name),
        "BICRAFT_BROWSER_REQUIRED: {why}"
    );
    eprintln!("note: {why}; skipped");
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
    let mut child = Command::new(cli())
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

/// The browser on `url`, with a throwaway profile, until what this gives is dropped.
fn browser(which: &Browser, profile: &Path, url: &str) -> Box<dyn std::any::Any> {
    std::fs::create_dir_all(profile).unwrap();
    let exe = match which {
        Browser::Firefox(exe) => exe,
        Browser::Chromium(exe) => return Box::new(chromium(exe, profile, url, &[])),
        Browser::Driven(..) => return Box::new(which.open(profile, url)),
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
    Box::new(Kill(child))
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
            // the port is the browser's choice, written in its profile (`cdp`)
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
    let out = Command::new(cli())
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
fn bicraft_view_in_a_browser(which: Which) {
    let Some(exe) = installed(which) else {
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

/// `bicraft-cli view --control` in a browser that takes real key presses. `None` (with a note)
/// without it or the browser app.
fn pressed_page(which: Which, tmp: &TempDir) -> Option<(Kill, Agent, Box<dyn Page>)> {
    let browser = driven(which)?;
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
    let mut page = browser.open(&profile, &url);
    let agent = Agent {
        base: vec!["--control".into(), file.to_string_lossy().into_owned()],
        shots: shots_dir(tmp, "keys"),
    };
    agent.wait_ready();
    // the fixture has a group saved by BIcraft 0.9.0: what its reader has to say of it is shown over the page
    let state = agent.call("ui.close", json!({"what": "dialog"}));
    assert_eq!(state["dialog"], false, "{state}");
    page.eval("document.getElementById('bicraft_canvas').focus()");
    Some((server, agent, page))
}

/// The page's region of what the focus reached.
const SAID: &str = "document.getElementById('bicraft_words_focus').textContent";

/// Presses a key until the focus region says something that contains `words`, at most `n` times.
fn press_until(page: &mut dyn Page, key: (&str, u32, u8), words: &str, n: usize) -> String {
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

/// Shift+F10 on a focused visual opens its menu at every press, whatever the browser's own
/// `contextmenu` event and the time the page takes to draw.
fn shift_f10_opens_a_visuals_menu_at_every_press_in_a_browser(which: Which) {
    let tmp = TempDir::new("browser-menu");
    let Some((_server, agent, mut page)) = pressed_page(which, &tmp) else {
        return;
    };
    page.eval("(window.menus = 0, addEventListener('contextmenu', () => window.menus++, true), 0)");
    press_until(&mut *page, ("F6", 117, CTRL), "Report canvas", 12);
    let visual = press_until(&mut *page, ("Tab", 9, 0), ", visual", 4);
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
fn the_page_says_what_the_focus_reached_in_a_browser(which: Which) {
    let tmp = TempDir::new("browser-said");
    let Some((_server, agent, mut page)) = pressed_page(which, &tmp) else {
        return;
    };
    assert_eq!(page.eval(SAID), "", "nothing before a key");
    // every text the region takes, as a screen reader hears it
    page.eval(
        "(window.said = [], new MutationObserver(() => window.said.push(document.getElementById(
         'bicraft_words_focus').textContent)).observe(document.getElementById(
         'bicraft_words_focus'), {childList: true, characterData: true, subtree: true}), 0)",
    );
    press_until(&mut *page, ("F6", 117, CTRL), ", ", 1);
    let first = press_until(&mut *page, ("F6", 117, CTRL), "Focus: ", 1);
    assert!(first.contains(", button") || first.contains(", tab"), "{first:?}");
    let next = press_until(&mut *page, ("Tab", 9, 0), "", 1);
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

/// The keys of the app that a browser has a use for too are kept from the browser, and those the app
/// does not use where it is are left to it; Alt+Q opens the palette, whose Ctrl+Shift+P Firefox keeps.
fn the_app_has_its_keys_before_the_browser(which: Which) {
    let tmp = TempDir::new("browser-kept");
    let Some((_server, agent, mut page)) = pressed_page(which, &tmp) else {
        return;
    };
    // after the page's own listener, which came first on the window
    page.eval(
        "(window.kept = {}, addEventListener('keydown', e => { kept[e.key] = e.defaultPrevented }, true), 0)",
    );
    let mut kept = |key: &str, code: u32, modifiers: u8| {
        page.eval(&format!("(delete kept[{0}], 0)", json!(key)));
        page.press(key, code, modifiers);
        page.until(&format!("{} in kept", json!(key)));
        let focused = page.eval("document.hasFocus()");
        assert_eq!(focused, true, "{key}: the browser took the focus");
        page.eval(&format!("kept[{}]", json!(key))) == true
    };
    assert!(kept("F6", 117, CTRL));
    assert!(kept("F6", 117, CTRL | SHIFT));
    assert!(kept("F6", 117, 0));
    assert!(!kept("f", 70, CTRL), "the browser's find, on the report");
    agent.call("ui.set", json!({"view": "query"}));
    agent.call("ui.wait", json!({}));
    assert!(kept("f", 70, CTRL), "the query's find");
    agent.call("ui.set", json!({"view": "report"}));
    agent.call("ui.wait", json!({}));
    assert!(kept("q", 81, ALT));
    agent.call("ui.wait", json!({}));
    let state = agent.call("ui.inspect", json!({}));
    assert!(state["palette"].is_object(), "{}", state["palette"]);
}

/// Text copied in the app is pasted in a field of the page, and the other way round, through the
/// browser's clipboard.
fn text_goes_through_the_clipboard_both_ways(which: Which) {
    let tmp = TempDir::new("browser-clipboard");
    let Some((_server, agent, mut page)) = pressed_page(which, &tmp) else {
        return;
    };
    let (all, copy, paste) = (("a", 65), ("c", 67), ("v", 86));
    let press = |page: &mut dyn Page, keys: &[(&str, u32)]| {
        for (key, code) in keys {
            page.press(key, *code, CTRL);
            page.listen(Duration::from_millis(300));
        }
    };
    agent.call("ui.palette", json!({"open": true, "query": "measure"}));
    agent.call("ui.wait", json!({}));
    press(&mut *page, &[all, copy]);
    page.eval("(window.box = document.body.appendChild(document.createElement('textarea')), box.style.position = 'fixed', box.focus(), 0)");
    press(&mut *page, &[paste]);
    page.until("box.value === 'measure'");
    page.eval("(box.value = 'slicer', 0)");
    press(&mut *page, &[all, copy]);
    page.eval("(box.remove(), document.getElementById('bicraft_canvas').focus(), 0)");
    agent.call("ui.palette", json!({"open": true, "query": ""}));
    agent.call("ui.wait", json!({}));
    press(&mut *page, &[paste]);
    agent.call("ui.wait", json!({}));
    let state = agent.call("ui.inspect", json!({}));
    assert_eq!(state["palette"]["query"], "slicer", "{}", state["palette"]);
}

/// The full app's panes as elements of the page, as a screen reader's own keys walk them: headings,
/// lists and buttons once asked for, kept in place when nothing about them changed, whose use is a
/// click on what they stand for.
fn the_panes_are_elements_of_the_page_in_a_browser(which: Which) {
    let tmp = TempDir::new("browser-panes");
    let Some((_server, agent, mut page)) = pressed_page(which, &tmp) else {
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
        "(window.tab = [...{WINDOW}.querySelectorAll('h2')].find(e => e.textContent === 'Page tabs')
         .nextElementSibling.nextElementSibling, window.tab.focus(), window.tab.click())"
    ));
    page.until("window.tab.getAttribute('aria-current') === 'true'");
    assert!(
        page.eval(&format!(
            "{WINDOW}.textContent.includes('Report page: ' + window.tab.textContent)"
        )) == true
    );
    assert_eq!(page.eval("document.activeElement === window.tab"), true);
    agent.shot("keys-2-panes.png");
}

/// `bicraft-cli serve --viewer-control` over a workspace `ws1` that holds the fixture, and its app page open in a
/// browser; the pictures go in `shots`. `None` (with a note) without the browser app.
fn served_app(exe: &Browser, tmp: &TempDir, shots: &str) -> Option<(Kill, Box<dyn std::any::Any>, Agent)> {
    let root = tmp.path().join("root");
    copy_dir(&fixture(), &root.join("ws1"));
    let file = tmp.path().join("control-serve.json");
    let port = free_port();
    let listen = format!("127.0.0.1:{port}");
    let origin = format!("http://127.0.0.1:{port}");
    let server = spawn(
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
    )?;
    let token: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert_eq!(token["kind"], "serve");
    let page = browser(
        exe,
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
        shots: shots_dir(tmp, shots),
    };
    agent.wait_ready();
    Some((server, page, agent))
}

/// `bicraft-cli serve --viewer-control`: the workspace's app page opens a file in a document tab,
/// runs a command on it, switches page and tab, opens the palette and a form; the agent lists its
/// views and addresses the document view.
fn bicraft_serve_in_a_browser(which: Which) {
    let Some(exe) = installed(which) else {
        return;
    };
    let tmp = TempDir::new("browser-serve");
    let Some((_server, _browser, agent)) = served_app(&exe, &tmp, "serve") else {
        return;
    };
    let file = tmp.path().join("control-serve.json");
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

/// The older HTML page under a mouse ([`html_page`]).
fn the_html_page_by_clicks(which: Which) {
    html_page::clicks(which);
}

/// The same page on systems that ask for more contrast, or for their own colours ([`html_page`]).
fn the_html_page_reads_in_every_contrast(which: Which) {
    html_page::contrasts(which);
}

/// The Performance analyzer records what the page itself took to draw: each visual refreshed, and those a
/// filter has evaluated again, has the time of its drawing in this browser.
fn the_performance_analyzer_times_the_pages_drawing(which: Which) {
    let Some(exe) = installed(which) else {
        return;
    };
    let tmp = TempDir::new("browser-perf");
    let Some((_server, _browser, agent)) = served_app(&exe, &tmp, "perf") else {
        return;
    };
    agent.call("app.open", json!({"path": "visuals.pbip"}));
    let s = agent.call("ui.wait", json!({}));
    let page = page_names(&s)[0].clone();
    let run = |id: &str, params: Value| {
        let r = agent.call("command", json!({"command": id, "params": params}));
        agent.call("ui.wait", json!({}));
        r
    };
    run("perf.start", json!({}));
    // the events of `cause` all timed, once the page has given its times back
    let timed = |cause: &str, least: usize| {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let r = run("perf.results", json!({}));
            let events = r.to_string();
            let found = find(&r, "events").and_then(Value::as_array).cloned();
            let mine: Vec<Value> = found
                .unwrap_or_else(|| panic!("no events in {events}"))
                .into_iter()
                .filter(|e| e["cause"] == cause)
                .collect();
            let whole = |e: &Value| {
                // (Firefox's clock goes by whole milliseconds: a small visual takes none of them)
                let least = if which == Which::Firefox {
                    0.0
                } else {
                    f64::MIN_POSITIVE
                };
                e["render_ms"].as_f64().is_some_and(|x| x >= least)
                    && e["evaluation_ms"].as_f64().is_some_and(|x| x >= 0.0)
            };
            if mine.len() >= least && mine.iter().all(whole) {
                return mine;
            }
            assert!(Instant::now() < deadline, "{cause}: never all timed: {events}");
            std::thread::sleep(Duration::from_millis(300));
        }
    };
    run("perf.refresh", json!({"page": page}));
    let all = timed("refresh", 10);
    agent.shot("perf-1-refreshed.png");
    let took: f64 = all.iter().filter_map(|e| e["render_ms"].as_f64()).sum();
    assert!(took > 0.0 && took < 60_000.0, "{took} ms");
    // a filter has the visuals evaluated again, without Refresh
    run(
        "page.filter",
        json!({"page": page, "field": "Sales[Region]", "in": ["East"]}),
    );
    timed("view", 3);
    agent.shot("perf-2-filtered.png");
    run("perf.stop", json!({}));
}

/// The value of the first key `name` in `v`, however deep.
fn find<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    match v {
        Value::Object(o) => o.get(name).or_else(|| o.values().find_map(|x| find(x, name))),
        Value::Array(a) => a.iter().find_map(|x| find(x, name)),
        _ => None,
    }
}

/// What a tab asks while its view opens again ([`tabs`]).
fn what_is_done_while_a_file_opens_again(which: Which) {
    tabs::what_is_done_while_a_file_opens_again(which);
}

/// Documents behind, and a page nobody sees ([`tabs`]).
fn documents_nobody_looks_at(which: Which) {
    tabs::documents_nobody_looks_at(which);
}

/// Six windows of one server, all seen ([`tabs`]).
fn six_windows_side_by_side(which: Which) {
    tabs::six_windows_side_by_side(which);
}

/// One page left open for days ([`day`]).
fn a_page_open_for_days(which: Which) {
    day::a_page_open_for_days(which);
}

/// What the hand waits for in the page ([`gestures`]).
fn the_page_by_gesture(which: Which) {
    gestures::the_page_by_gesture(which);
}

/// An embedded report's figures beside the engine's, and what its roles hide ([`figures`]).
fn a_frames_figures_are_the_engines_under_each_role(which: Which) {
    figures::a_frames_figures_are_the_engines_under_each_role(which);
}

fn a_phone_reads_the_page_before_the_app_is_there(which: Which) {
    phone_opens::a_phone_reads_the_page_before_the_app_is_there(which);
}

fn the_first_click_counts(which: Which) {
    clicks::the_first_click_counts(which);
}

/// A page left open as its reader's sign-in ends, and the owner's screen ([`logins`]).
fn a_page_left_open_says_that_its_login_ended(which: Which) {
    logins::a_page_left_open_says_that_its_login_ended(which);
}

fn a_page_left_open_behind_a_sign_in_proxy_says_that_the_session_ended(which: Which) {
    logins::a_page_left_open_behind_a_sign_in_proxy_says_that_the_session_ended(which);
}

fn an_owner_makes_and_ends_an_embed_token_in_a_browser(which: Which) {
    logins::an_owner_makes_and_ends_an_embed_token_in_a_browser(which);
}

/// Two people edit one report at once for a day while five read it ([`editors`]).
fn two_editors_for_a_day(which: Which) {
    editors::two_editors_for_a_day(which);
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
    let out = Command::new(cli())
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
fn a_report_framed_by_another_site_in_a_browser(which: Which) {
    let Some(exe) = installed(which) else {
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
