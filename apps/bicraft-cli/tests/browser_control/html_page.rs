//! The older HTML page (`bicraft-cli view --ui html`, docs/dev/interface.md "The older HTML page") worked with a
//! mouse in a real browser, and read in every setting of contrast a system has. Its pictures are compared
//! with one another, in one run and on one machine: what a click changes and what it leaves, and the page as it
//! was once the click is undone. So no picture is kept, and no machine has pictures of its own.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::json;

use super::{
    Kill, TempDir, Which, cdp, cli, copy_dir, driven, fixture, free_port, missing, shots_dir, spawn,
};

/// The fixture's pages and visuals (`bicraft-cli run --cmd report.summary`).
const CHARTS: &str = "ReportSection68b399afc6ae";
const TABLES: &str = "ReportSection0d3d12eff6b5";
const COLUMNS: &str = "a424065f0e659be6f184";
const BARS: &str = "d0269265f29f47b19a07";
const CARD: &str = "0a24405f568e08d04e92";
const REGIONS: &str = "c3f6a83cc426087d1283";
const TABLE: &str = "dddcbd13270d3be16c9f";

/// The page open in a browser; its server and its folders end with it.
struct Opened {
    page: Box<dyn super::Page>,
    downloads: PathBuf,
    shots: PathBuf,
    _server: Kill,
    _tmp: TempDir,
}

/// `None`, with a note, in a browser whose protocol holds no mouse.
fn open(which: Which, name: &str) -> Option<Opened> {
    let browser = driven(which)?;
    if which != Which::Chromium {
        missing(which, "the HTML page is worked in Chromium alone");
        return None;
    }
    let tmp = TempDir::new(name);
    let work = tmp.path().join("work");
    copy_dir(&fixture(), &work);
    let file = work.join("visuals.pbip");
    // a second level under the bar chart's categories: it drills
    let level = json!({"page": CHARTS, "visual": BARS, "role": "Category", "field": "Sales[Product]"});
    let done = Command::new(cli())
        .arg("run")
        .arg("--open")
        .arg(&file)
        .args(["--cmd", &format!("visual.bind={level}"), "--save"])
        .output()
        .unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stdout));
    let port = free_port().to_string();
    let file = file.to_string_lossy().into_owned();
    let server = spawn(
        &[
            "view",
            &file,
            "--ui",
            "html",
            "--port",
            &port,
            "--no-open-button",
            "--lang",
            "en",
            "--as-of",
            "2026-01-01",
        ],
        "live viewer at",
    )?;
    let profile = tmp.path().join("profile");
    let page = browser.open(&profile, &format!("http://127.0.0.1:{port}/"));
    let mut o = Opened {
        page,
        downloads: profile.join("downloads"),
        shots: shots_dir(&tmp, name),
        _server: server,
        _tmp: tmp,
    };
    o.tab().sized((1280.0, 800.0));
    o.page.until("document.querySelectorAll('.vis svg').length > 8");
    Some(o)
}

impl Opened {
    fn tab(&mut self) -> &mut cdp::Tab {
        self.page.hand().unwrap()
    }

    /// The place on screen of the first element of `css`.
    fn place(&mut self, css: &str) -> [f64; 4] {
        let css = json!(css);
        self.page.until(&format!("!!document.querySelector({css})"));
        let r = self.page.eval(&format!(
            "(() => {{ const r = document.querySelector({css}).getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; }})()"
        ));
        [0, 1, 2, 3].map(|i| r[i].as_f64().unwrap())
    }

    /// Clicks the middle of an element with the mouse, which then goes to the page's corner.
    fn click(&mut self, css: &str) {
        let [x, y, w, h] = self.place(css);
        self.click_at((x + w / 2.0, y + h / 2.0));
    }

    fn click_at(&mut self, at: (f64, f64)) {
        for kind in ["mouseMoved", "mousePressed", "mouseReleased"] {
            self.tab().mouse(kind, at);
            self.page.listen(Duration::from_millis(40));
        }
        self.tab().mouse("mouseMoved", (2.0, 798.0));
    }

    /// The pictures of the visuals of a page, by name, once two in a row are the same.
    fn pictures(&mut self) -> Vec<(String, String)> {
        let start = Instant::now();
        let mut last = Vec::new();
        loop {
            self.page.listen(Duration::from_millis(400));
            let all = self.page.eval(
                "[...document.querySelectorAll('.vis[data-ixv]')].map(e => { const r = e.getBoundingClientRect(); \
                 return [e.dataset.ixv, r.x, r.y, r.width, r.height]; })",
            );
            let all = all.as_array().unwrap().clone();
            let now: Vec<(String, String)> = all
                .iter()
                .map(|v| {
                    let place = [1, 2, 3, 4].map(|i| v[i].as_f64().unwrap());
                    (v[0].as_str().unwrap().to_string(), self.tab().part(place))
                })
                .collect();
            if now == last && !now.is_empty() {
                return now;
            }
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "the page never comes to rest"
            );
            last = now;
        }
    }

    /// The text of a visual, its title left out.
    fn words(&mut self, visual: &str) -> String {
        let css = json!(format!(".vis[data-ixv=\"{visual}\"] .rb"));
        let text = self
            .page
            .eval(&format!("document.querySelector({css}).textContent"));
        text.as_str().unwrap().to_string()
    }

    /// The file a click saves.
    fn saved(&mut self, extension: &str) -> Vec<u8> {
        let start = Instant::now();
        loop {
            let files = std::fs::read_dir(&self.downloads).unwrap().flatten();
            let found = files
                .map(|f| f.path())
                .find(|p| p.extension().is_some_and(|e| e == extension));
            if let Some(f) = found {
                return std::fs::read(f).unwrap();
            }
            let said = self.page.eval("document.getElementById('ixmsg')?.textContent");
            assert!(
                start.elapsed() < Duration::from_secs(60),
                "no {extension}: the page says {said}"
            );
            self.page.listen(Duration::from_millis(100));
        }
    }
}

/// The visuals whose picture is not the same in the two.
fn changed(before: &[(String, String)], after: &[(String, String)]) -> Vec<String> {
    let other = |(name, picture): &&(String, String)| !after.iter().any(|(n, p)| n == name && p == picture);
    before.iter().filter(other).map(|(n, _)| n.clone()).collect()
}

fn tab_of(title: &str) -> String {
    format!(".ptab[title^=\"{title}\"]")
}

pub fn clicks(which: Which) {
    let Some(mut o) = open(which, "html-clicks") else {
        return;
    };
    let first = o.pictures();
    assert_eq!(first.len(), 12);
    o.page.picture(&o.shots.join("1-open.png"));

    // a page's tab, and back
    o.click(&tab_of("Tables"));
    o.page.until(&format!(
        "!!document.querySelector('.vis[data-ixp=\"{TABLES}\"]')"
    ));
    let tables = o.pictures();

    // an item of a slicer: the table beside it has its rows alone
    let rows = o.words(TABLE);
    o.click(&format!(
        ".vis[data-ixv=\"{REGIONS}\"] .sli[aria-label=\"South\"]"
    ));
    o.page.until(
        "document.querySelector('.sli[aria-label=\"South\"]').ariaChecked === 'true' \
         && document.querySelector('.sli[aria-label=\"East\"]').ariaChecked === 'false'",
    );
    let south = o.pictures();
    assert!(changed(&tables, &south).contains(&TABLE.to_string()));
    let words = o.words(TABLE);
    assert!(
        rows.contains("North") && !words.contains("North"),
        "{rows}\n{words}"
    );
    o.page.picture(&o.shots.join("2-south.png"));
    o.click(&tab_of("Charts"));
    o.page.until(&format!(
        "!!document.querySelector('.vis[data-ixp=\"{CHARTS}\"]')"
    ));
    assert_eq!(changed(&first, &o.pictures()), Vec::<String>::new());

    // a column: the others are highlighted or filtered, its own chart too; clicked again, nothing is left of it
    let total = o.words(CARD);
    let column = format!(".vis[data-ixv=\"{COLUMNS}\"] rect.ixh");
    o.click(&column);
    o.page.until(&format!(
        "document.querySelector('.vis[data-ixv=\"{CARD}\"] .rb').textContent !== {}",
        json!(total)
    ));
    let selected = o.pictures();
    o.page.picture(&o.shots.join("3-selected.png"));
    let touched = changed(&first, &selected);
    assert!(
        touched.contains(&COLUMNS.to_string()) && touched.len() > 8,
        "{touched:?}"
    );
    o.click(&column);
    assert_eq!(changed(&first, &o.pictures()), Vec::<String>::new());
    assert_eq!(o.words(CARD), total);

    // the next level of the bars, for them alone, and up again
    let drill = |n: usize| format!(".vis[data-ixv=\"{BARS}\"] .dh button:nth-of-type({n})");
    let buttons = o.page.eval(&format!(
        "[...document.querySelectorAll('.vis[data-ixv=\"{BARS}\"] .dh button')].map(b => b.title)"
    ));
    let at = |what: &str| {
        let all = buttons.as_array().unwrap();
        1 + all
            .iter()
            .position(|t| t.as_str().is_some_and(|t| t.contains(what)))
            .unwrap_or_else(|| panic!("no {what} in {buttons}"))
    };
    o.click(&drill(at("next level")));
    o.page.until(&format!(
        "!document.querySelector('.vis[data-ixv=\"{BARS}\"] .rb').textContent.includes('Clothing')"
    ));
    assert_eq!(changed(&first, &o.pictures()), [BARS]);
    o.click(&drill(at("Drill up")));
    assert_eq!(changed(&first, &o.pictures()), Vec::<String>::new());

    // the two exports
    o.click(&format!(".vis[data-ixv=\"{COLUMNS}\"] .vmore"));
    o.click("#exportgo");
    let csv = String::from_utf8(o.saved("csv")).unwrap();
    assert!(csv.contains("Region") && csv.contains("East"), "{csv}");
    o.click("#exportpdf");
    o.click("#ixpop .row button");
    assert!(o.saved("pdf").starts_with(b"%PDF-"));
}

/// The texts of the page under 4.5:1 on what lies behind them, worked out from the styles the browser
/// applies. A chart is a drawing, judged where it is drawn.
const FAINT: &str = r"(() => {
  const parse = c => {
    const v = c.replace(/^[a-z]+\((srgb )?/, '').replace(')', '').split(/[ ,/]+/).map(Number), k = c.startsWith('color(') ? 255 : 1;
    return [v[0] * k, v[1] * k, v[2] * k, v[3] === undefined ? 1 : v[3]];
  };
  const over = (a, b) => [0, 1, 2].map(i => a[i] * a[3] + b[i] * (1 - a[3])).concat(1);
  const light = c => { const f = x => (x /= 255) <= .03928 ? x / 12.92 : ((x + .055) / 1.055) ** 2.4; return .2126 * f(c[0]) + .7152 * f(c[1]) + .0722 * f(c[2]); };
  const out = new Set(), walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const text = walk.currentNode, e = text.parentElement, words = text.data.trim(), range = document.createRange();
    if (!words || e.closest('.rv, script, style')) continue;
    range.selectNode(text);
    const box = range.getBoundingClientRect(), style = getComputedStyle(e), above = [];
    if (!box.width || !box.height || style.visibility !== 'visible') continue;
    for (let x = e; x; x = x.parentElement) above.unshift(getComputedStyle(x));
    let back = [255, 255, 255, 1], seen = 1;
    for (const s of above) { back = over(parse(s.backgroundColor), back); seen *= +s.opacity; }
    if (!seen) continue;
    const ink = parse(style.color), lights = [light(over([ink[0], ink[1], ink[2], ink[3] * seen], back)), light(back)].sort((a, b) => b - a);
    let ratio = (lights[0] + .05) / (lights[1] + .05);
    // under forced colours the browser lays its own plate behind letters, unless told not to
    const plate = matchMedia('(forced-colors: active)').matches && style.forcedColorAdjust !== 'none';
    if (plate && above.some(s => s.backgroundColor === style.color && s.backgroundColor !== 'rgba(0, 0, 0, 0)')) ratio = 1;
    if (ratio < 4.5) out.add(`${ratio.toFixed(2)} ${e.tagName}.${e.className} ${words.slice(0, 40)}`);
  }
  return [...out];
})()";

pub fn contrasts(which: Which) {
    let Some(mut o) = open(which, "html-contrast") else {
        return;
    };
    let systems: [(&str, &[(&str, &str)]); 5] = [
        ("light", &[("prefers-color-scheme", "light")]),
        ("dark", &[("prefers-color-scheme", "dark")]),
        ("more", &[("prefers-contrast", "more")]),
        (
            "forced",
            &[("forced-colors", "active"), ("prefers-color-scheme", "light")],
        ),
        (
            "forced-dark",
            &[("forced-colors", "active"), ("prefers-color-scheme", "dark")],
        ),
    ];
    let mut faint = Vec::new();
    for (name, settings) in systems {
        o.tab().on_a_system(settings);
        let mut look = |o: &mut Opened, what: &str| {
            o.page.listen(Duration::from_millis(600));
            let shot = o.shots.join(format!("{name}-{what}.png"));
            o.page.picture(Path::new(&shot));
            for t in o.page.eval(FAINT).as_array().into_iter().flatten() {
                faint.push(format!("{name}, {what}: {}", t.as_str().unwrap_or_default()));
            }
        };
        let asked = if name == "light" || name == "dark" {
            "off"
        } else {
            "on"
        };
        o.page.until(&format!(
            "document.documentElement.dataset.contrast === '{asked}'"
        ));
        look(&mut o, "report");
        o.click("#exportpdf");
        look(&mut o, "export");
        o.page.press("Escape", 27, 0);
        for n in [2, 3, 1] {
            o.click(&format!("#tabs button:nth-of-type({n})"));
            look(&mut o, &format!("view-{n}"));
        }
    }
    assert!(faint.is_empty(), "{}", faint.join("\n"));
}
