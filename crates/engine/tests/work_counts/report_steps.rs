//! What the commands of a page allocate, in a small report and in one of many pages: a copy of the report, of its
//! files or of its pages at each of them is seen here, whatever the machine (G1359).

use bicraft_engine::Session;
use serde_json::{Value, json};

const RING: &str = "bicraftRing";

/// Runs `id` with `p`, and what it answers.
fn run(s: &mut Session, id: &str, p: &Value) -> Value {
    s.execute(id, p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// A report of `pages` pages, each with eight visuals that have a phone layout, and the visuals of the first one.
fn report(pages: usize) -> (Session, Vec<String>) {
    let mut s = Session::new();
    run(&mut s, "model.new", &json!({"name": "M"}));
    let names: Vec<String> = (0..pages).map(|p| format!("P{p}")).collect();
    run(&mut s, "report.new", &json!({"pages": names}));
    let mut first = Vec::new();
    for page in &names {
        for i in 0..8 {
            let kind = [RING, "card", "textbox", "actionButton"][i % 4];
            let p =
                json!({"page": page, "visual_type": kind, "x": 10 * i, "y": 0, "width": 90, "height": 90});
            let visual = run(&mut s, "visual.add", &p)["visual"]
                .as_str()
                .unwrap()
                .to_string();
            let place = json!({"visual": visual, "x": 0, "y": 40 * i, "width": 300, "height": 40});
            run(
                &mut s,
                "visual.mobile",
                &json!({"page": page, "visuals": [place]}),
            );
            let title = json!({"page": page, "visual": visual, "title": "A title of some length"});
            run(&mut s, "visual.set_title", &title);
            if *page == names[0] {
                first.push(visual);
            }
        }
    }
    (s, first)
}

/// What an edit of the first page allocates, by command, each once the command has run a first time (what is made
/// once in a process is made then).
fn costs(pages: usize) -> Vec<(String, u64)> {
    let (mut s, v) = report(pages);
    let on = |i: usize, more: Value| {
        let mut p = json!({"page": "P0", "visual": v[i]});
        p.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        p
    };
    let place = |i: usize, y: usize| json!({"visual": v[i], "x": 0, "y": y, "width": 200, "height": 80});
    let steps = |n: usize| {
        let color = format!("#1020{:02X}", n + 16);
        let identity = ["Press", "Poster"][n % 2];
        let ring = json!({"page": "P0", "visual_type": RING, "x": n, "y": 0, "width": 90, "height": 90});
        vec![
            ("visual.add", ring),
            (
                "visual.format",
                on(
                    0,
                    json!({"objects": [{"object": "colors", "property": "part1", "value": color}], "background": {"show": true, "color": color}}),
                ),
            ),
            (
                "visual.format",
                on(1, json!({"border": {"show": true, "color": color}})),
            ),
            ("visual.set_title", on(1, json!({"title": format!("Title {n}")}))),
            ("identity.apply", on(0, json!({"name": identity}))),
            ("textbox.set", on(2, json!({"text": format!("Text {n}")}))),
            (
                "visual.set_action",
                on(
                    3,
                    json!({"type": "page_navigation", "destination": format!("P{}", 1 + n % 2)}),
                ),
            ),
            (
                "page.format",
                json!({"page": "P0", "background_color": color, "wallpaper_color": color}),
            ),
            (
                "visual.mobile",
                json!({"page": "P0", "visuals": [place(0, 10 * n), place(1, 90 + n)]}),
            ),
            (
                "visual.mobile_format",
                on(1, json!({"border": {"show": true, "color": color}})),
            ),
        ]
    };
    for (id, p) in steps(0) {
        run(&mut s, id, &p);
    }
    let batch = steps(1)
        .into_iter()
        .map(|(id, p)| (id.to_string(), p))
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for (id, p) in steps(2) {
        let bytes = allocation_counter::measure(|| {
            run(&mut s, id, &p);
        })
        .bytes_total;
        out.push((id.to_string(), bytes));
    }
    // as a macro, a template or an agent runs them
    let whole = allocation_counter::measure(|| {
        s.batch_atomic(&batch).unwrap();
    });
    out.push(("a batch of them".into(), whole.bytes_total));
    out
}

/// Thirty more pages of eight visuals add next to nothing to what a command of the first page allocates.
#[test]
fn a_command_of_a_page_does_not_work_on_the_others() {
    let (few, many) = (costs(3), costs(33));
    for ((id, few), (_, many)) in few.iter().zip(&many) {
        println!("{id}: {few} bytes, {many} in a report of 33 pages");
    }
    let grown: Vec<_> = few
        .iter()
        .zip(&many)
        .filter(|(a, b)| b.1 > a.1 + a.1 / 4 + 32_768)
        .collect();
    assert!(grown.is_empty(), "the pages beside it cost: {grown:?}");
}
