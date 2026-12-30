//! What an embedded report shows and hides, read in the page itself: under each of two model roles, as
//! it opens, after a slicer's item, after a click in a chart, after a renewed token and after the
//! token of another role, every figure of the page is what `bicraft-cli dax-query` answers on a file
//! that holds the role's rows alone; what a role hides is in neither the page, what the page was sent,
//! nor the files it saves.
//! Role: check role (embedding)

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::embedding::{SOON, START, Setup, Site, look, moved, on, press, reach, says, site_eval, using};
use super::{Page, SHIFT, Which, cli, driven, shots_dir};

const FILE: &str = "reports/figures.pbip";
/// The regions, the product only that region sells and the growers of its products.
const REGIONS: [(&str, &str, &str); 3] = [
    ("East", "Pears", "Grower Alder"),
    ("West", "Plums", "Grower Birch"),
    ("North", "Walnuts", "Grower Cedar"),
];
/// The measures, whose totals do not add up from their rows but for the first.
const MEASURES: [(&str, &str); 4] = [
    ("Total", "SUM(Sales[Amount])"),
    ("Mean", "AVERAGE(Sales[Amount])"),
    ("Buyers", "DISTINCTCOUNT(Sales[Buyer])"),
    ("Share", "DIVIDE([Total], CALCULATE([Total], ALL(Sales)))"),
];

/// The rows of `region`, or of all, as an M table.
fn rows(region: Option<&str>) -> String {
    let rows: Vec<String> = (0..90_u32)
        .filter_map(|i| {
            let (r, own, grower) = REGIONS[i as usize % 3];
            let product = ["Apples", own, "Cherries"][(i / 3) as usize % 3];
            let (kind, buyer) = (["Retail", "Trade"][(i / 7) as usize % 2], i * 5 % 11);
            let amount = f64::from(i * 37 % 101) + f64::from(i) / 4.0;
            region.is_none_or(|x| x == r).then(|| {
                format!("{{\"{r}\", \"{product}\", \"{kind}\", \"{grower}\", \"Buyer {buyer}\", {amount}}}")
            })
        })
        .collect();
    format!(
        "#table({{\"Region\", \"Product\", \"Kind\", \"Grower\", \"Buyer\", \"Amount\"}}, {{{}}})",
        rows.join(", ")
    )
}

/// The report at `to`: a slicer, a card, a chart and a table with its total, and a page of growers.
/// With `region`, the model holds that region's rows and no role; without, them all and a role
/// for East and for West, which hides the growers' column from West.
fn write(to: &Path, region: Option<&str>) {
    let mut steps = vec![
        ("model.new", json!({"name": "Sales"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows(region)}}),
        ),
    ];
    for c in ["Region", "Product", "Kind", "Grower", "Buyer", "Amount"] {
        let ty = if c == "Amount" { "double" } else { "string" };
        steps.push((
            "column.add",
            json!({"table": "Sales", "name": c, "data_type": ty}),
        ));
    }
    for (name, dax) in MEASURES {
        let m = json!({"table": "Sales", "name": name, "expression": dax, "format_string": "0.000"});
        steps.push(("measure.add", m));
    }
    if region.is_none() {
        for role in ["East", "West"] {
            let filter = format!("[Region] = \"{role}\"");
            steps.push(("role.add", json!({"name": role})));
            steps.push((
                "role.set_filter",
                json!({"role": role, "table": "Sales", "filter_expression": filter}),
            ));
        }
        steps.push((
            "role.set_permission",
            json!({"role": "West", "table": "Sales", "column": "Grower", "metadata_permission": "none"}),
        ));
    }
    let field = |role: &str, field: &str| json!({"role": role, "field": field});
    let mut table = vec![field("Values", "Sales[Kind]")];
    table.extend(MEASURES.map(|(m, _)| field("Values", &format!("[{m}]"))));
    steps.push(("report.new", json!({})));
    steps.push((
        "page.rename",
        json!({"page": "Page 1", "display_name": "Overview"}),
    ));
    steps.push(("page.add", json!({"display_name": "Growers"})));
    for (page, kind, at, fields) in [
        (
            "Overview",
            "slicer",
            [20, 20, 240, 300],
            vec![field("Values", "Sales[Product]")],
        ),
        (
            "Overview",
            "card",
            [280, 20, 300, 300],
            vec![field("Values", "[Total]")],
        ),
        (
            "Overview",
            "barChart",
            [600, 20, 660, 300],
            vec![field("Category", "Sales[Product]"), field("Y", "[Total]")],
        ),
        ("Overview", "tableEx", [20, 340, 1240, 340], table),
        (
            "Growers",
            "tableEx",
            [20, 20, 600, 600],
            vec![field("Values", "Sales[Grower]"), field("Values", "[Total]")],
        ),
    ] {
        let [x, y, width, height] = at;
        steps.push((
            "visual.add",
            json!({"page": page, "visual_type": kind, "x": x, "y": y, "width": width, "height": height, "fields": fields}),
        ));
    }
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    steps.push(("file.save_as", json!({"path": to})));
    let mut s = bicraft_engine::Session::new();
    for (id, p) in steps {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// The figures of a page: those of the chart by product, those of the table by kind and its
/// total, the card's.
type Figures = BTreeMap<String, Vec<f64>>;

/// What `bicraft-cli dax-query` answers on `file` for the page with its products held to `products`.
fn engine(file: &Path, products: &[&str]) -> Figures {
    let named: Vec<String> = products.iter().map(|p| json!(p).to_string()).collect();
    let held = if named.is_empty() {
        String::new()
    } else {
        format!(", Sales[Product] IN {{{}}}", named.join(", "))
    };
    let all: String = MEASURES.map(|(m, _)| format!(", \"{m}\", [{m}]")).concat();
    let query = format!(
        "EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES(Sales[Product]), \"Total\", [Total]){held})\n\
         EVALUATE CALCULATETABLE(ADDCOLUMNS(VALUES(Sales[Kind]){all}){held})\n\
         EVALUATE CALCULATETABLE(ROW({}){held})",
        &all[2..]
    );
    let out = Command::new(cli())
        .arg("dax-query")
        .arg(file)
        .arg(&query)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{query}: {text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: Value = serde_json::from_str(&text).unwrap();
    let mut figures = Figures::new();
    for (i, (what, key)) in [
        ("chart", Some("Sales[Product]")),
        ("table", Some("Sales[Kind]")),
        ("table", None),
    ]
    .into_iter()
    .enumerate()
    {
        for row in v["results"][i]["rows"].as_array().unwrap() {
            let name = key.map_or("Total", |k| row[k].as_str().unwrap());
            let of = |m: &str| row[format!("[{m}]")].as_f64();
            let values = MEASURES.iter().filter_map(|(m, _)| of(m)).collect();
            figures.insert(format!("{what} {name}"), values);
        }
    }
    let total = figures["table Total"][0];
    figures.insert("card".into(), vec![total]);
    figures
}

/// The figures the page says in words, as [`engine`] names them.
fn shown(p: &mut dyn Page) -> Figures {
    let read = "[...document.querySelectorAll('#bicraft_words section')].map(s => [s.querySelector('h2').textContent, \
                [...s.querySelectorAll('tbody tr')].map(r => [...r.children].map(c => c.textContent))])";
    let mut figures = Figures::new();
    for part in p.in_frame(read).as_array().into_iter().flatten() {
        let heading = part[0].as_str().unwrap();
        let what = if heading.ends_with("bar chart") {
            "chart"
        } else if heading.ends_with("Table") {
            "table"
        } else if heading.ends_with("Card") {
            "card"
        } else {
            continue;
        };
        for row in part[1].as_array().unwrap() {
            let cells: Vec<&str> = row.as_array().unwrap().iter().filter_map(Value::as_str).collect();
            let values = cells.iter().filter_map(|c| c.parse().ok()).collect();
            let name = if what == "card" {
                "card".to_string()
            } else {
                format!("{what} {}", cells[0])
            };
            figures.insert(name, values);
        }
    }
    figures
}

/// The figures of both, one line each, for a person to read.
fn beside(shown: &Figures, engine: &Figures) -> String {
    let mut names: Vec<&String> = shown.keys().chain(engine.keys()).collect();
    names.sort();
    names.dedup();
    let of = |f: &Figures, n: &String| f.get(n).map_or("-".to_string(), |v| format!("{v:.3?}"));
    names
        .iter()
        .map(|n| format!("  {n}: page {} engine {}\n", of(shown, n), of(engine, n)))
        .collect()
}

/// Waits until the page shows the figures of `engine`: all of them and no other. A figure is
/// written with three decimals. The words leave the total of a table out (G1206): the PDF has it.
fn agree(p: &mut dyn Page, what: &str, engine: &Figures) {
    let mut engine = engine.clone();
    engine.remove("table Total");
    let engine = &engine;
    let same = |a: &Figures| {
        a.len() == engine.len()
            && a.iter().all(|(k, v)| {
                engine.get(k).is_some_and(|w| {
                    v.len() == w.len() && v.iter().zip(w).all(|(x, y)| (x - y).abs() < 0.000_51)
                })
            })
    };
    let start = Instant::now();
    loop {
        let page = shown(p);
        if same(&page) {
            eprintln!("{what}: the page and the engine\n{}", beside(&page, engine));
            return;
        }
        assert!(start.elapsed() < SOON, "{what}:\n{}", beside(&page, engine));
        p.listen(Duration::from_millis(200));
    }
}

/// Keeps every answer the frame is given from now on, and the token each request holds.
fn overhear(p: &mut dyn Page) {
    p.in_frame(
        "(() => { window.heard = []; window.bearers = []; const ask = window.fetch; \
         window.fetch = async (...a) => { const q = a[0].headers ?? new Headers(a[1]?.headers); \
         bearers.push(q.get('authorization') ?? ''); const r = await ask.apply(window, a); \
         if (!r.url.includes('/api/events')) r.clone().text().then(t => heard.push(t)); return r; }; return true; })()",
    );
}

/// The page whole and what it was sent hold `there`, and none of `hidden`.
fn holds(p: &mut dyn Page, what: &str, there: &[&str], hidden: &[&str]) {
    let count = |p: &mut dyn Page, text: &str| {
        let script = format!(
            "[document.documentElement.outerHTML, heard.join(' ')].map(t => t.split({}).length - 1)",
            json!(text)
        );
        let n = p.in_frame(&script);
        [n[0].as_u64().unwrap(), n[1].as_u64().unwrap()]
    };
    for t in there {
        let n = count(p, t);
        assert!(
            n[0] > 0 && n[1] > 0,
            "{what}: {t} is not where it is looked for: {n:?}"
        );
    }
    for t in hidden {
        assert_eq!(
            count(p, t),
            [0, 0],
            "{what}: {t}, in the page and what it was sent"
        );
    }
}

/// Clicks down the chart with the mouse until a bar is picked; its product.
fn click_a_bar(p: &mut dyn Page) -> String {
    let picked = "[...document.querySelectorAll('#bicraft_words section')]\
                  .filter(s => s.querySelector('h2').textContent.endsWith('bar chart'))\
                  .flatMap(s => [...s.querySelectorAll('[aria-pressed=true]')]).map(b => b.textContent)[0] ?? ''";
    let size = p.in_frame("[innerWidth, innerHeight]");
    let (w, h) = (size[0].as_f64().unwrap(), size[1].as_f64().unwrap());
    for step in 0..24 {
        // the chart is in the right half of the page, above its middle; every bar starts at its left
        p.click_in_frame(w * 0.62, h * (0.12 + 0.015 * f64::from(step)));
        p.listen(Duration::from_millis(500));
        let said = p.in_frame(picked);
        if let Some(name) = said.as_str().filter(|s| !s.is_empty()) {
            return name.to_string();
        }
    }
    panic!("no bar was under the mouse");
}

/// The files the page saved, taken away; waits for one of `ext`.
fn saved(p: &mut dyn Page, files: &Path, ext: &str) -> Vec<u8> {
    let start = Instant::now();
    loop {
        for f in std::fs::read_dir(files).unwrap().flatten() {
            let bytes = std::fs::read(f.path()).unwrap_or_default();
            if f.path().extension().is_some_and(|x| x == ext) && !bytes.is_empty() {
                std::fs::remove_file(f.path()).unwrap();
                return bytes;
            }
        }
        assert!(start.elapsed() < SOON, "no .{ext} was saved");
        p.listen(Duration::from_millis(200));
    }
}

/// The page's PDF, then the table's data as CSV: the engine's figures, and none of `hidden`.
fn exports_agree(p: &mut dyn Page, files: &Path, engine: &Figures, hidden: &[&str]) {
    site_eval(p, "frame.focus()");
    reach(p, "Export to PDF");
    press(p, "Enter", 13, 0);
    let pdf = saved(p, files, "pdf");
    p.listen(Duration::from_secs(1));
    p.close_others();
    let read = bicraft_render::pdf_read::inspect(&pdf).unwrap();
    let text: String = read.pages.iter().map(|p| p.text.as_str()).collect();
    for (name, values) in engine.iter().filter(|(k, _)| k.starts_with("table ")) {
        for v in values {
            assert!(text.contains(&format!("{v:.3}")), "{name} {v}: {text}");
        }
    }
    for h in hidden {
        assert!(!text.contains(h) && !holds_bytes(&pdf, h), "{h} is in the PDF");
    }

    site_eval(p, "frame.focus()");
    reach(p, "Table");
    moved(p, "F10", 121, SHIFT);
    down_to(p, "Export data");
    moved(p, "Enter", 13, 0);
    reach(p, ".csv");
    press(p, " ", 32, 0);
    reach(p, "Download");
    press(p, "Enter", 13, 0);
    let csv = String::from_utf8(saved(p, files, "csv")).unwrap();
    for (name, values) in engine.iter().filter(|(k, _)| k.starts_with("table ")) {
        let Some(line) = name
            .strip_prefix("table ")
            .and_then(|n| csv.lines().find(|l| l.contains(n) && !l.contains("Mean")))
        else {
            // the file has the rows, not the total under them
            assert_eq!(name, "table Total", "{csv}");
            continue;
        };
        let cells: Vec<f64> = line
            .split(',')
            .filter_map(|c| c.trim_matches('"').parse().ok())
            .collect();
        let near =
            cells.len() == values.len() && cells.iter().zip(values).all(|(a, b)| (a - b).abs() < 0.000_51);
        assert!(near, "{name} {values:?}: {csv}");
    }
    for h in hidden {
        assert!(!csv.contains(h), "{h}: {csv}");
    }
    press(p, "Escape", 27, 0);
}

fn holds_bytes(bytes: &[u8], text: &str) -> bool {
    bytes.windows(text.len()).any(|w| w == text.as_bytes())
}

/// The arrow down a menu until the focus is on `name`.
fn down_to(p: &mut dyn Page, name: &str) {
    let mut heard = vec![on(p)];
    while heard.len() < 30 {
        if heard.last().is_some_and(|h| h.contains(name)) {
            return;
        }
        heard.push(moved(p, "ArrowDown", 40, 0));
    }
    panic!("the menu has no {name}: {heard:?}");
}

/// The page's figures under each role, whatever its reader and its site do; and what each role hides.
pub fn a_frames_figures_are_the_engines_under_each_role(which: Which) {
    let Some(browser) = driven(which) else { return };
    let set = Setup::new("embed-figures");
    write(&set.tmp.join("root").join("sales").join(FILE), None);
    let truth = ["East", "West"].map(|role| -> (&str, PathBuf) {
        let to = set.tmp.join(format!("truth-{role}")).join("sales.pbip");
        write(&to, Some(role));
        (role, to)
    });
    let truth = |role: &str| truth.iter().find(|t| t.0 == role).unwrap().1.clone();
    let shots = shots_dir(&set.tmp, "embed-figures");
    let site = Site::start();
    let Some((_server, at)) = set.serve(&site.origin, &[]) else {
        return;
    };
    site.guide_page(&at, "?page=Overview&tabs=1");
    for (role, own, other) in [("East", "Pears", "West"), ("West", "Plums", "East")] {
        let of = |r: &str| REGIONS.iter().find(|x| x.0 == r).copied().unwrap();
        let hidden_from = |r: &str| -> Vec<&str> {
            let mut all: Vec<&str> = REGIONS
                .iter()
                .filter(|x| x.0 != r)
                .flat_map(|x| [x.0, x.1, x.2])
                .collect();
            // the filters of the roles, the text of the measures and the source's rows
            all.extend(["[Region]", "SUM(", "#table"]);
            if r == "West" {
                all.push(of(r).2);
            }
            all
        };
        let hidden = hidden_from(role);
        let ask = |r: &str| json!({"file": FILE, "model_roles": [r], "export": ["pdf", "data"]});
        let file = truth(role);
        site.asks(&at, &set.owner, ask(role));
        let mut p = look(&browser, &set.tmp, role, &site);
        let files = set.tmp.join(role).join("downloads");
        p.wait_in_frame("the report", &says("Overview"), START);
        overhear(&mut *p);
        p.picture(&shots.join(format!("{role}-1-open.png")));
        agree(&mut *p, &format!("{role}, as it opens"), &engine(&file, &[]));

        using(&mut *p, own);
        agree(
            &mut *p,
            &format!("{role}, {own} in the slicer"),
            &engine(&file, &[own]),
        );
        p.picture(&shots.join(format!("{role}-2-slicer.png")));
        exports_agree(&mut *p, &files, &engine(&file, &[own]), &hidden);
        using(&mut *p, own);
        agree(
            &mut *p,
            &format!("{role}, the slicer cleared"),
            &engine(&file, &[]),
        );

        // a bar filters the others and leaves the chart whole
        let bar = click_a_bar(&mut *p);
        let picked = ["Apples", "Cherries", own]
            .into_iter()
            .find(|x| bar.contains(x))
            .unwrap_or_else(|| panic!("{bar}"));
        let clicked = |file: &Path, product: &str| {
            let mut f = engine(file, &[product]);
            f.retain(|k, _| !k.starts_with("chart"));
            f.extend(
                engine(file, &[])
                    .into_iter()
                    .filter(|(k, _)| k.starts_with("chart")),
            );
            f
        };
        let held = clicked(&file, picked);
        agree(&mut *p, &format!("{role}, a click on {picked}"), &held);
        p.picture(&shots.join(format!("{role}-3-click.png")));

        // the token renewed for the same reader: the click holds, and the next request has the new one
        let renew = "fresh().then((t) => (frame.contentWindow.postMessage({ type: 'bicraft-embed-token', token: t.token }, server), 0))";
        let renewed = |p: &mut dyn Page| {
            let n = site.asked();
            site_eval(p, renew);
            let start = Instant::now();
            while site.asked() == n {
                assert!(start.elapsed() < SOON, "the site asked for no token");
                p.listen(Duration::from_millis(100));
            }
            p.listen(Duration::from_secs(1));
            json!(format!("Bearer {}", site.token(n)["token"].as_str().unwrap()))
        };
        let token = renewed(&mut *p);
        agree(&mut *p, &format!("{role}, the token renewed"), &held);
        // the click left that product alone in the slicer
        using(&mut *p, picked);
        let both = engine(&file, &[picked]);
        agree(&mut *p, &format!("{role}, then {picked} in the slicer"), &both);
        assert_eq!(
            p.in_frame("bearers.at(-1)"),
            token,
            "the new token is the one sent"
        );
        using(&mut *p, picked);
        agree(&mut *p, &format!("{role}, the slicer cleared again"), &held);

        using(&mut *p, "Growers");
        p.wait_in_frame(
            "the page of growers",
            "document.querySelector('#bicraft_words h1').textContent.endsWith('Growers')",
            SOON,
        );
        p.listen(Duration::from_secs(1));
        p.picture(&shots.join(format!("{role}-4-growers.png")));
        let mut there = vec![own];
        if role == "East" {
            p.wait_in_frame("the grower", &says(of(role).2), SOON);
        }
        using(&mut *p, "Overview");
        agree(&mut *p, &format!("{role}, back on the page"), &held);
        there.push("Apples");
        holds(&mut *p, role, &there, &hidden);

        // the token of the other role in the same frame: its figures by themselves, on the same page,
        // and nothing more of the first's; nobody is told that an access ended
        site.asks(&at, &set.owner, ask(other));
        p.in_frame(
            "(heard.length = 0, window.ended = false, new MutationObserver(() => { ended ||= \
             document.body.textContent.includes('has ended') }).observe(document.body, \
             {subtree: true, childList: true, characterData: true}), true)",
        );
        renewed(&mut *p);
        let theirs = truth(other);
        agree(
            &mut *p,
            &format!("{role}'s frame, {other}'s token"),
            &engine(&theirs, &[]),
        );
        p.picture(&shots.join(format!("{role}-5-other-role.png")));
        using(&mut *p, "Apples");
        agree(
            &mut *p,
            &format!("{role}'s frame, {other}'s token, Apples in the slicer"),
            &engine(&theirs, &["Apples"]),
        );
        assert_eq!(p.in_frame("ended"), false);
        p.listen(Duration::from_secs(1));
        holds(&mut *p, other, &[of(other).1], &hidden_from(other));
    }
}
