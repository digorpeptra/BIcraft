//! The first click or tap counts (docs/gaps-open.md, G1224): an embedded report worked by a hand that
//! does not wait for the page. The pointer comes onto a button, rests 0 to 1500 ms, presses and lets go
//! 60 ms later; a finger comes with no hover before it. Each must act once, on a machine at rest and
//! on one six times slower.
//!
//! `BICRAFT_CLICK_ROUNDS` (2 by default) is how many times each is made: the count lost and the count
//! that acted twice are told for each.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::embedding::{FILE, SECRET, START, ask_token};
use super::{Page, TempDir, Which, cdp, driven, free_port, shots_dir, spawn};

/// How long the pointer rests on the button before it presses.
const RESTS: [u64; 5] = [0, 16, 60, 200, 1500];
/// The window's size.
const VIEW: (f64, f64) = (1280.0, 800.0);
/// How long a press lasts.
const HELD: Duration = Duration::from_millis(60);

/// Two pages of 1280 x 720, each with a button to the other at one place, drawn otherwise under the
/// pointer and pressed; a slicer, a chart and a table beside it.
fn write_report(root: &Path) {
    let rows =
        r##"#table({"Region", "Amount"}, {{"East", 100}, {"West", 50}, {"North", 70}, {"South", 20}})"##;
    let mut s = bicraft_engine::Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Clicks"}));
    run(
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
    );
    for (name, ty) in [("Region", "string"), ("Amount", "int64")] {
        run(
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        );
    }
    run(
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run("report.new", json!({}));
    run("page.rename", json!({"page": "Page 1", "display_name": "Here"}));
    run("page.add", json!({"display_name": "There"}));
    for (page, to) in [("Here", "There"), ("There", "Here")] {
        let b = run(
            "button.add",
            json!({"page": page, "kind": "blank", "x": 40, "y": 40, "width": 300, "height": 80}),
        );
        let b = b["visual"].clone();
        run(
            "visual.format",
            json!({"page": page, "visual": b, "objects": [
                {"object": "text", "property": "show", "value": true},
                {"object": "text", "property": "text", "value": format!("Go {to}")},
                {"object": "fill", "property": "show", "value": true},
                {"object": "fill", "property": "fillColor", "value": {"color": "#A0C0E0"}},
                {"object": "fill", "property": "fillColor", "value": {"color": "#40C040"}, "state": "hover"},
                {"object": "fill", "property": "fillColor", "value": {"color": "#C04040"}, "state": "press"},
            ]}),
        );
        run(
            "visual.set_action",
            json!({"page": page, "visual": b, "type": "page_navigation", "destination": to}),
        );
        for (kind, x, y, w, h, fields) in [
            ("slicer", 40, 160, 300, 500, vec![("Values", "Sales[Region]")]),
            (
                "clusteredColumnChart",
                400,
                40,
                800,
                300,
                vec![("Category", "Sales[Region]"), ("Y", "[Total]")],
            ),
            (
                "tableEx",
                400,
                380,
                800,
                280,
                vec![("Values", "Sales[Region]"), ("Values", "[Total]")],
            ),
        ] {
            let fields: Vec<Value> = fields
                .iter()
                .map(|(role, field)| json!({"role": role, "field": field}))
                .collect();
            run(
                "visual.add",
                json!({"page": page, "visual_type": kind, "x": x, "y": y, "width": w, "height": h, "fields": fields}),
            );
        }
    }
    let file = root.join("sales").join(FILE);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    run("file.save_as", json!({"path": file}));
}

/// The page shown, in words.
fn shown(p: &mut cdp::Tab) -> String {
    let title = "document.querySelector('#bicraft_words_report h1')?.textContent ?? ''";
    p.eval(title).as_str().unwrap_or_default().to_string()
}

/// How many actions the page has sent.
fn sent(p: &cdp::Tab) -> usize {
    let log = p.log().unwrap_or_default();
    log.iter()
        .filter(|l| l.starts_with("\"POST\"") && l.contains("/api/interact"))
        .count()
}

/// Where report position (`x`, `y`) of a page of 1280 x 720 is in a window of 1280 x 800 that shows
/// nothing but the page ([`VIEW`]): fitted, 16 points left around it.
fn at(x: f64, y: f64) -> (f64, f64) {
    let zoom = (VIEW.0 - 32.0) / 1280.0;
    (16.0 + x * zoom, (VIEW.1 - 720.0 * zoom) / 2.0 + y * zoom)
}

/// What is clicked, and where it is on the page.
const BUTTON: (&str, f64, f64) = ("the button", 190.0, 80.0);
const OTHERS: [(&str, f64, f64); 3] = [
    ("a slicer's item", 56.0, 197.0),
    ("a chart's column", 553.0, 206.0),
    ("a table's cell", 435.0, 529.0),
];

/// One way to click.
struct Way {
    finger: bool,
    rest: u64,
}

/// A click at `what`: whether another page came, and how many actions it sent.
fn click(p: &mut cdp::Tab, what: (&str, f64, f64), w: &Way) -> (bool, usize) {
    let (before, asked) = (shown(p), sent(p));
    let (button, away) = (at(what.1, what.2), at(20.0, 700.0));
    if w.finger {
        p.finger("touchStart", button);
    } else {
        p.mouse("mouseMoved", away);
        p.listen(Duration::from_millis(400));
        p.mouse("mouseMoved", button);
        std::thread::sleep(Duration::from_millis(w.rest));
        p.mouse("mousePressed", button);
    }
    std::thread::sleep(HELD);
    if w.finger {
        p.finger("touchEnd", button);
    } else {
        p.mouse("mouseReleased", button);
    }
    // the button's page comes; the others show their selection where they are
    let start = Instant::now();
    let done = |p: &mut cdp::Tab| sent(p) > asked && (what != BUTTON || shown(p) != before);
    while !done(p) && start.elapsed() < Duration::from_secs(6) {
        p.listen(Duration::from_millis(50));
    }
    // what a click counted twice would do: the button of the other page is at the same place
    p.listen(Duration::from_millis(800));
    (shown(p) != before, sent(p) - asked)
}

/// The first click counts, see the module docs.
pub fn the_first_click_counts(which: Which) {
    let Some(browser) = driven(which) else { return };
    let tmp = TempDir::new("browser-clicks");
    write_report(&tmp.join("root"));
    std::fs::write(tmp.join("embed.secret"), SECRET).unwrap();
    let owner = bicraft_auth::tokens::generate().unwrap();
    let hash = bicraft_auth::tokens::hash_token(&owner).unwrap();
    let entry = bicraft_auth::tokens::entry_json("portal", &hash, &[], &[]);
    std::fs::write(tmp.join("tokens.json"), json!([entry]).to_string()).unwrap();
    let path = |name: &str| tmp.join(name).to_string_lossy().into_owned();
    let listen = format!("127.0.0.1:{}", free_port());
    let site = format!("http://{listen}");
    let args = [
        "serve",
        "--root",
        &path("root"),
        "--listen",
        &listen,
        "--api-tokens",
        &path("tokens.json"),
        "--owner-grant",
        "token:portal=sales",
        "--embed-origin",
        &site,
        "--embed-secret-file",
        &path("embed.secret"),
        "--drain-on-stdin-close",
    ];
    let Some(_server) = spawn(&args, &listen) else {
        return;
    };
    let (status, t) = ask_token(&listen, &owner, &json!({"file": FILE, "ttl_secs": 3600}));
    assert_eq!(status, 200, "{t}");
    let token = t["token"].as_str().unwrap();
    let url = format!("{site}/w/sales/view/embed/?tabs=0#token={token}");
    let mut page = browser.open(&tmp.join("profile"), &url);
    let Some(p) = page.hand() else {
        eprintln!("note: no pointer is driven in this browser; skipped");
        return;
    };
    let start = Instant::now();
    while shown(p).is_empty() {
        assert!(start.elapsed() < START, "the report never showed");
        p.listen(Duration::from_millis(200));
    }
    p.sized(VIEW);
    p.listen(Duration::from_secs(3));
    let shots = shots_dir(&tmp, "clicks");
    p.picture(&shots.join("1-page.png"));

    let rounds = std::env::var("BICRAFT_CLICK_ROUNDS").ok();
    let rounds: usize = rounds.and_then(|v| v.parse().ok()).unwrap_or(2);
    let mut wrong = Vec::new();
    for slow in [1, 6] {
        p.slowed(slow);
        for finger in [false, true] {
            p.takes_a_finger(finger);
            // a finger does not rest before it presses
            let rests = if finger { &RESTS[..1] } else { &RESTS[..] };
            let ways = rests.iter().map(|rest| (BUTTON, *rest));
            let others = OTHERS.iter().map(|o| (*o, if finger { 0 } else { 60 }));
            for (what, rest) in ways.chain(others) {
                // a selection made is undone by the next click: an even number leaves the page as it
                // was, each thing where the next one looks for it
                let rounds = if what == BUTTON {
                    rounds
                } else {
                    rounds.next_multiple_of(2)
                };
                let (mut lost, mut twice) = (0, 0);
                for _ in 0..rounds {
                    let (came, actions) = click(p, what, &Way { finger, rest });
                    lost += usize::from(actions == 0 || (what == BUTTON && !came));
                    twice += usize::from(actions > 1);
                }
                let hand = if finger { "a finger" } else { "the mouse" };
                let line = format!(
                    "{hand}, {rest} ms on {}, {slow} times slower: {lost} lost, {twice} twice, of {rounds}",
                    what.0
                );
                eprintln!("{line}");
                if lost + twice > 0 {
                    wrong.push(line);
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
