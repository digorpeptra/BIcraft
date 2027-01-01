//! Events on a curve (G1241): what happened that day, over the lines of the Line / Area+. Each case is
//! also in the golden file, where both drawers are held equal.

use std::collections::HashMap;

use bicraft_engine::Session;
use bicraft_render::hits::HitAction;
use bicraft_render::{chart_pack, look, spec};
use serde_json::{Value, json};

type Case = crate::story_tests::Case;

/// The days of 2025 from `from`, `n` of them, one series of values, `events` on the first row.
fn daily(n: usize, events: &str) -> Vec<Value> {
    (0..n)
        .map(|i| {
            let ms = 1_735_689_600_000.0 + i as f64 * 86_400_000.0;
            let v = 60.0 + ((i * 7) % 13) as f64 + (i / 9) as f64;
            let e = if i == 0 { json!(events) } else { Value::Null };
            json!([spec::date_text(ms, false), null, v, null, null, e])
        })
        .collect()
}

const THREE: &str = "Price rise\t2025-02-03\t\tPrice\tFrom 9.90 to 11.90\thttps://example.com/prices\n\
Spring campaign\t2025-03-10\t2025-03-24\tCampaign\t\t\n\
Outage of the shop\t2025-04-28\t\t\tTwo hours\t";

/// `n` events over the 120 first days of 2025, some of them on the same day.
fn many(n: usize) -> String {
    let l: Vec<String> = (0..n)
        .map(|i| {
            let ms = 1_735_689_600_000.0 + ((i * 37) % 120) as f64 * 86_400_000.0;
            format!("Event {i}\t{}", spec::date_text(ms, false))
        })
        .collect();
    l.join("\n")
}

pub(crate) fn cases() -> Vec<Case> {
    let of = |rows: Vec<Value>, more: Value| {
        let mut v = json!({"rows": rows, "formats": ["yyyy-mm-dd", "", "0"], "options": {}});
        for (k, x) in more.as_object().unwrap() {
            v[k] = x.clone();
        }
        v
    };
    let dark = json!({"colors": ["#8BBAFF", "#FFBD59"], "background": "#1D2230"});
    let named = |cells: [&str; 6]| -> Vec<Value> {
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun"]
            .iter()
            .zip(cells)
            .enumerate()
            .flat_map(|(i, (m, e))| {
                ["North", "South"]
                    .map(|s| json!([m, s, 10 + i * 3 + s.len(), null, null, e]))
                    .to_vec()
            })
            .collect()
    };
    let sale = "Sale\t2025-02-20\t2025-04-02";
    vec![
        (
            "events_three",
            "linearea",
            of(daily(120, THREE), json!({})),
            640.0,
            300.0,
        ),
        (
            "events_three_dark_fr",
            "linearea",
            of(
                daily(120, THREE),
                json!({"lang": "fr", "theme": dark, "formats": ["dd/mm/yyyy"],
                       "options": {"area": true, "stylePreset": "bold", "note1At": "2025-03-12", "note1Text": "Record"}}),
            ),
            640.0,
            300.0,
        ),
        (
            "events_three_narrow",
            "linearea",
            of(daily(120, THREE), json!({})),
            190.0,
            170.0,
        ),
        (
            "events_many",
            "linearea",
            of(daily(120, &many(200)), json!({})),
            640.0,
            300.0,
        ),
        (
            "events_many_dark_narrow",
            "linearea",
            of(daily(120, &many(200)), json!({"theme": dark})),
            190.0,
            170.0,
        ),
        (
            "events_too_many",
            "linearea",
            of(
                daily(
                    120,
                    &format!(
                        "{}\nBefore\t2024-12-31\nAfter\t2025-05-01\nLast day, at noon\t2025-04-30T12:00",
                        many(1100)
                    ),
                ),
                json!({}),
            ),
            480.0,
            260.0,
        ),
        (
            "events_low",
            "linearea",
            of(daily(120, THREE), json!({})),
            300.0,
            90.0,
        ),
        (
            "events_of_named_values",
            "linearea",
            of(
                named(["", sale, sale, "Strike\n", sale, ""]),
                json!({"formats": [""]}),
            ),
            480.0,
            260.0,
        ),
        (
            "events_without_titles_rtl",
            "linearea",
            of(
                daily(60, THREE),
                json!({"options": {"eventTitles": false, "styleDirection": "rtl"}}),
            ),
            420.0,
            240.0,
        ),
    ]
}

fn laid(input: &Value, w: f64, h: f64) -> (Vec<Value>, Vec<Value>) {
    let o = chart_pack::layout("linearea", input, w, h).json();
    let list = |k: &str| o[k].as_array().unwrap().clone();
    (list("prims"), list("hits"))
}

fn case(name: &str) -> (Vec<Value>, Vec<Value>) {
    let (_, _, input, w, h) = cases().into_iter().find(|c| c.0 == name).unwrap();
    laid(&input, w, h)
}

fn marks(hits: &[Value]) -> Vec<&Value> {
    hits.iter().filter(|h| h["events"].is_number()).collect()
}

fn says(hit: &Value, text: &str) -> bool {
    hit["tip"].to_string().contains(text)
}

/// Where a mark is: the middle of its shape.
fn at(prims: &[Value], hit: &Value) -> f64 {
    let p = &prims[hit["prim"].as_u64().unwrap() as usize];
    match p["t"].as_str() {
        Some("rect") => p["x"].as_f64().unwrap() + p["w"].as_f64().unwrap() / 2.0,
        _ => p["points"][0][0].as_f64().unwrap(),
    }
}

#[test]
fn each_event_has_a_mark_that_says_it() {
    let (prims, hits) = case("events_three");
    let m = marks(&hits);
    assert_eq!(m.len(), 3);
    assert!(says(m[0], "Price rise") && says(m[0], "2025-02-03") && says(m[0], "From 9.90 to 11.90"));
    assert_eq!(m[0]["link"], "https://example.com/prices");
    assert!(m[2]["link"].is_null());
    // over the point of its day
    let days = daily(120, "");
    let day = days.iter().position(|r| r[0] == "2025-02-03").unwrap();
    let point = hits.iter().find(|h| h["row"] == json!(day)).unwrap();
    let cx = prims[point["prim"].as_u64().unwrap() as usize]["cx"]
        .as_f64()
        .unwrap();
    assert!((at(&prims, m[0]) - cx).abs() < 0.02);
    // the campaign lasts: a shade from its first day to its last
    let shade = prims
        .iter()
        .find(|p| p["t"] == "rect" && p["opacity"] == 0.1)
        .unwrap();
    assert!((shade["x"].as_f64().unwrap() - at(&prims, m[1])).abs() < 0.02);
    assert!(says(m[1], "2025-03-10 – 2025-03-24"));
    // their titles are written, for a page on paper
    for t in ["Price rise", "Spring campaign", "Outage of the shop"] {
        assert!(prims.iter().any(|p| p["text"] == t), "{t}");
    }
}

#[test]
fn events_close_together_are_one_mark_with_their_number() {
    for (name, all) in [("events_many", 200), ("events_many_dark_narrow", 200)] {
        let (prims, hits) = case(name);
        let m = marks(&hits);
        let n: u64 = m.iter().map(|h| h["events"].as_u64().unwrap()).sum();
        assert_eq!(n, all, "{name}: every event is counted once");
        let mut end = f64::NEG_INFINITY;
        for h in &m {
            let i = h["prim"].as_u64().unwrap() as usize;
            let (x, w) = (prims[i]["x"].as_f64(), prims[i]["w"].as_f64());
            let (Some(x), Some(w)) = (x, w) else { continue };
            assert!(x >= end, "{name}: marks apart");
            end = x + w;
            assert_eq!(prims[i + 1]["text"], json!(h["events"].to_string()), "{name}");
        }
        assert!(m.iter().any(|h| says(h, " more")), "{name}");
    }
}

#[test]
fn what_is_not_drawn_is_said() {
    let (prims, hits) = case("events_too_many");
    let text: String = prims
        .iter()
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("|");
    // 1100 and three more, a thousand read
    assert!(text.contains("Events not drawn: 103"), "{text}");
    assert!(!marks(&hits).is_empty());
    // those of another time than the lines' are not missing from them
    let around = "Before\t2024-12-31\nAfter\t2025-05-01\nAt noon\t2025-04-30T12:00";
    let input = json!({"rows": daily(120, around), "options": {}});
    let (prims, hits) = laid(&input, 480.0, 260.0);
    assert_eq!(marks(&hits).len(), 1, "the last day has its whole day");
    assert!(says(marks(&hits)[0], "At noon"));
    let cut = |p: &Value| p["text"].as_str().is_some_and(|t| t.starts_with("Events"));
    assert!(!prims.iter().any(cut));
    // a name the lines do not have is
    let named = json!([
        ["Jan", null, 3, null, null, "Here"],
        ["Feb", null, null, null, null, "Nowhere"]
    ]);
    let (prims, hits) = laid(&json!({"rows": named, "options": {}}), 480.0, 260.0);
    assert_eq!(marks(&hits).len(), 1);
    assert!(prims.iter().any(|p| p["text"] == "Events outside the data: 1"));
}

/// A low visual keeps its lines, under the marks.
#[test]
fn a_low_visual_keeps_its_lines() {
    let (prims, hits) = case("events_low");
    assert_eq!(marks(&hits).len(), 3);
    assert!(prims.iter().any(|p| p["t"] == "path"));
}

/// Every series gives the events of its axis value again, and an event that lasts is given at each value.
#[test]
fn an_event_is_there_once_whatever_the_series() {
    let (prims, hits) = case("events_of_named_values");
    let m = marks(&hits);
    // February and March together, April's own, May apart from them
    assert_eq!(
        m.iter()
            .map(|h| h["events"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [1, 1, 1]
    );
    assert_eq!(m.iter().filter(|h| says(h, "Sale")).count(), 2);
    let shades = prims
        .iter()
        .filter(|p| p["t"] == "rect" && p["opacity"] == 0.1)
        .count();
    assert_eq!(shades, 1);
}

/// A row that holds events alone is no point: it neither breaks a line nor stretches the axis.
#[test]
fn a_row_of_events_alone_changes_no_line() {
    let plain = daily(60, "");
    let mut more = plain.clone();
    more.insert(0, json!(["2020-01-01", null, null, null, null, THREE]));
    let paths = |rows: Vec<Value>| -> Vec<Value> {
        let (prims, _) = laid(&json!({"rows": rows, "options": {}}), 480.0, 260.0);
        let l = prims.into_iter().filter(|p| p["t"] == "path");
        l.map(|p| {
            p["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|q| q[0].clone())
                .collect()
        })
        .collect()
    };
    assert_eq!(paths(plain), paths(more));
}

#[test]
fn the_words_of_events_are_read_on_what_is_under_them() {
    for (name, _, input, w, h) in cases() {
        let (prims, hits) = laid(&input, w, h);
        let ground = input["theme"]["background"].as_str().unwrap_or("#FFFFFF");
        for h in marks(&hits) {
            let i = h["prim"].as_u64().unwrap() as usize;
            let mark = prims[i]["fill"].as_str().unwrap();
            assert!(look::contrast(mark, ground) >= 4.5, "{name}: a mark");
            let Some(t) = prims.get(i + 1).filter(|p| p["t"] == "text") else {
                continue;
            };
            let under = if h["events"] == 1 { ground } else { mark };
            assert!(
                look::contrast(t["fill"].as_str().unwrap(), under) >= 4.5,
                "{name}: {t}"
            );
        }
    }
}

/// The reader may write anything in a title.
#[test]
fn odd_events_are_drawn_or_left() {
    let odd = [
        "\t\t\t\t\t",
        "\n\n\n",
        "x\t9999-12-31\t0001-01-01",
        "\t2025-01-05\t2025-01-04",
        "a\tnot a date\tnor this",
        "é\u{0}\u{202e}\t2025-01-03\t\t\t\tjavascript:alert(1)",
        "\t2025-01-09\t\tOnly a kind",
        "\u{1F600}\t2025-01-02T25:61",
    ];
    for e in odd {
        for (w, h) in [(0.0, 0.0), (60.0, 40.0), (400.0, 200.0)] {
            let (prims, hits) = laid(&json!({"rows": daily(20, e), "options": {}}), w, h);
            assert!(!prims.iter().any(|p| p.to_string().contains("null,")), "{e:?}");
            assert!(marks(&hits).iter().all(|m| m["link"].is_null()));
        }
    }
    let mut number = daily(20, "");
    number[3][5] = json!(12);
    let (_, hits) = laid(&json!({"rows": number, "options": {}}), 400.0, 200.0);
    assert!(marks(&hits).is_empty(), "a number is no event");
    let (_, hits) = laid(&json!({"rows": daily(20, odd[6]), "options": {}}), 400.0, 200.0);
    assert!(says(marks(&hits)[0], "Only a kind"));
}

// ---------------------------------------------------------------------------------------------
// In a report: the measure, the filters, the roles, the row added from the chart
// ---------------------------------------------------------------------------------------------

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const GUID: &str = "bicraftLineAreaPlus9D2B6F4A8C0E3B5D7F1A";

/// Sales by day of two countries, a calendar with a day more on each side, a list of countries, and
/// the line of the sales; its page and name.
fn shop(culture: &str) -> (Session, Value) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop", "culture": culture}));
    let days: Vec<Value> = (0..92)
        .map(|i| {
            let ms = 1_735_603_200_000.0 + f64::from(i) * 86_400_000.0;
            json!([spec::date_text(ms, false), &spec::date_text(ms, false)[..7]])
        })
        .collect();
    let sales: Vec<Value> = days[1..91]
        .iter()
        .enumerate()
        .flat_map(|(i, d)| ["France", "Spain"].map(|c| json!([d[0], c, 10 + (i * 7) % 11])))
        .collect();
    let date = |n: &str| json!({"name": n, "type": "date"});
    for (name, columns, rows) in [
        ("Calendar", json!([date("Day"), "Month"]), days),
        (
            "Countries",
            json!(["Country"]),
            vec![json!(["France"]), json!(["Spain"])],
        ),
        (
            "Sales",
            json!([date("Day"), "Country", {"name": "Amount", "type": "whole"}]),
            sales,
        ),
    ] {
        run(
            &mut s,
            "table.enter_data",
            json!({"name": name, "columns": columns, "rows": rows}),
        );
    }
    for (from, to) in [
        ("Sales[Day]", "Calendar[Day]"),
        ("Sales[Country]", "Countries[Country]"),
    ] {
        run(&mut s, "relationship.add", json!({"from": from, "to": to}));
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    let at = line(&mut s, "Calendar[Day]");
    (s, at)
}

fn line(s: &mut Session, axis: &str) -> Value {
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        s,
        "visual.add",
        json!({"page": page, "visual_type": GUID, "x": 10, "y": 10, "width": 800, "height": 300,
               "fields": [{"role": "axis", "field": axis}, {"role": "series", "field": "Countries[Country]"}, {"role": "value", "field": "[Total]"}]}),
    );
    json!({"page": page, "visual": v["visual"]})
}

fn with(at: &Value, more: Value) -> Value {
    let mut p = at.clone();
    for (k, v) in more.as_object().unwrap() {
        p[k] = v.clone();
    }
    p
}

/// The tooltips of the marks of events the page draws for the visual, in the reader's session.
fn drawn(s: &Session, at: &Value) -> Vec<Vec<(String, String)>> {
    let fonts = bicraft_render::FontBook::bundled_only();
    let o = bicraft_render::RenderOptions {
        system_fonts: false,
        hits: true,
        ..Default::default()
    };
    let img = bicraft_render::render_page(&s.snapshot(), 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o)
        .unwrap();
    img.hits
        .iter()
        .filter(|h| json!(h.visual) == at["visual"])
        .filter(|h| matches!(&h.action, HitAction::Menu(m) if m["kind"] == "event"))
        .map(|h| h.tip.clone())
        .collect()
}

fn events_table(s: &mut Session) {
    let date = |n: &str| json!({"name": n, "type": "date"});
    run(
        s,
        "table.enter_data",
        json!({"name": "What happened", "columns": [date("When"), date("Until"), "What", "Country"],
               "rows": [["2025-01-20", null, "Strike", "France"], ["2025-01-21", null, "Fair", "Spain"],
                        ["2025-02-10", "2025-02-20", "Campaign", "France"], [null, null, "No date", "France"]]}),
    );
    run(
        s,
        "relationship.add",
        json!({"from": "'What happened'[Country]", "to": "Countries[Country]"}),
    );
}

const NAMED: &str = r#"{"table": "What happened", "date": "When", "end": "Until", "title": "What"}"#;

#[test]
fn the_filters_and_the_roles_decide_which_events_there_are() {
    let (mut s, at) = shop("en-US");
    events_table(&mut s);
    let set = run(
        &mut s,
        "visual.set_events",
        with(&at, serde_json::from_str(NAMED).unwrap()),
    );
    assert_eq!(set["created_measure"], true);
    let marks = drawn(&s, &at);
    let texts = |m: &[Vec<(String, String)>]| format!("{m:?}");
    // a day apart they are one mark, of two
    assert_eq!(marks.len(), 2, "{marks:?}");
    assert_eq!(marks[0][0].1, "2", "{marks:?}");
    assert!(texts(&marks).contains("Strike") && texts(&marks).contains("Fair"));
    assert!(
        texts(&marks).contains("February 10, 2025 – Thursday, February 20, 2025"),
        "{marks:?}"
    );
    assert!(!texts(&marks).contains("No date"));

    // under a filter, and under a role that hides them, they are nowhere: not in the number either
    let out = |s: &mut Session| {
        let d = crate::tempdir::TempDir::new("events-export");
        let file = d.path().join("e.csv");
        run(s, "visual.export_data", with(&at, json!({"out": file})));
        std::fs::read_to_string(file).unwrap()
    };
    assert!(out(&mut s).contains("Fair"));
    let page = at["page"].clone();
    run(
        &mut s,
        "page.filter",
        json!({"page": page, "field": "Countries[Country]", "in": ["France"]}),
    );
    let marks = drawn(&s, &at);
    assert_eq!(marks[0][0].1, "Strike", "{marks:?}");
    assert!(!texts(&marks).contains("Fair") && !out(&mut s).contains("Fair"));
    run(&mut s, "page.clear_filters", json!({"page": page}));
    run(&mut s, "role.add", json!({"name": "Spain"}));
    run(
        &mut s,
        "role.set_filter",
        json!({"role": "Spain", "table": "Countries", "filter_expression": "Countries[Country] = \"Spain\""}),
    );
    run(
        &mut s,
        "view.interact",
        json!({"action": "view_as", "roles": ["Spain"]}),
    );
    let marks = drawn(&s, &at);
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0][0].1, "Fair", "{marks:?}");
    assert!(!out(&mut s).contains("Strike"));
}

/// A page on paper, or read by a screen reader, says them as a table: no tabs.
#[test]
fn the_values_in_words_say_the_events() {
    let (mut s, at) = shop("en-US");
    let event = json!({"date": "2025-03-04", "title": "Price rise", "detail": "From 9.90"});
    run(&mut s, "visual.add_event", with(&at, event));
    let fonts = bicraft_render::FontBook::bundled_only();
    let t = bicraft_render::words::text_tables(&s.snapshot(), 0, &fonts, None, 500, &HashMap::new());
    let table = &t[at["visual"].as_str().unwrap()];
    assert!(
        table.rows.iter().flatten().any(|c| c == "2025-03-04 Price rise"),
        "{table:?}"
    );
}

/// On an axis of months each event stands at the months of its days.
#[test]
fn events_stand_on_an_axis_without_dates() {
    let (mut s, _) = shop("en-US");
    events_table(&mut s);
    let at = line(&mut s, "Calendar[Month]");
    let all = with(&at, serde_json::from_str(NAMED).unwrap());
    run(&mut s, "visual.set_events", all.clone());
    let marks = drawn(&s, &at);
    assert_eq!(marks.len(), 2, "{marks:?}");
    assert_eq!(
        (marks[0][0].1.as_str(), marks[1][0].1.as_str()),
        ("2", "Campaign")
    );
    // the same again keeps the measure
    assert_eq!(run(&mut s, "visual.set_events", all)["created_measure"], false);
}

#[test]
fn an_event_added_from_the_chart_is_a_row_undone_in_one_step() {
    for (culture, named) in [
        ("en-US", "Events"),
        ("fr-FR", "Événements"),
        ("de-DE", "Ereignisse"),
    ] {
        let (mut s, at) = shop(culture);
        let tables = |s: &Session| s.model.as_ref().unwrap().tables.len();
        let (before, steps) = (
            tables(&s),
            run(&mut s, "edit.history", json!({}))["undo"]
                .as_array()
                .unwrap()
                .len(),
        );
        let first = with(
            &at,
            json!({"date": "2025-03-04", "title": "Price rise", "link": "https://example.com"}),
        );
        let out = run(&mut s, "visual.add_event", first);
        assert_eq!(
            (&out["table"], &out["created_table"]),
            (&json!(named), &json!(true))
        );
        let made = s.model.as_ref().unwrap().tables.last().unwrap();
        let columns: Vec<&str> = made.columns.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(columns.contains(&"Title"), culture == "en-US", "{columns:?}");
        let marks = drawn(&s, &at);
        assert!(
            marks.len() == 1 && marks[0][0].1 == "Price rise",
            "{culture}: {marks:?}"
        );
        assert_eq!(
            run(&mut s, "edit.history", json!({}))["undo"]
                .as_array()
                .unwrap()
                .len(),
            steps + 1
        );
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((tables(&s), drawn(&s, &at).len()), (before, 0));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(drawn(&s, &at).len(), 1);
        // the next one is a row of the same table, with a time now
        let second = json!({"date": "2025-01-07T14:30", "end": "2025-01-09", "title": "Outage\twith a tab", "kind": "Fault"});
        let out = run(&mut s, "visual.add_event", with(&at, second));
        assert_eq!(
            (&out["created_table"], &out["events"]),
            (&json!(false), &json!(2))
        );
        let marks = drawn(&s, &at);
        assert_eq!(marks.len(), 2, "{culture}: {marks:?}");
        assert!(marks[0][0].1 == "Outage with a tab", "{marks:?}");
        assert!(format!("{:?}", marks[0]).contains("14:30"), "{marks:?}");
        // another visual takes the same table
        let other = line(&mut s, "Calendar[Month]");
        let out = run(
            &mut s,
            "visual.add_event",
            with(&other, json!({"date": "2025-02-03", "title": "Fair"})),
        );
        assert_eq!((&out["table"], &out["events"]), (&json!(named), &json!(3)));
        assert_eq!(
            (drawn(&s, &at).len(), drawn(&s, &other).len()),
            (3, 3),
            "{culture}"
        );
    }
}

/// An event is corrected or taken away from its mark: in its table, for every visual, in one step.
#[test]
fn an_event_is_corrected_and_removed_from_its_mark() {
    for culture in ["en-US", "fr-FR"] {
        let (mut s, at) = shop(culture);
        for p in [
            json!({"date": "2025-01-07", "title": "Fair", "kind": "Shop"}),
            json!({"date": "2025-02-03", "title": "Outage"}),
            json!({"date": "2025-03-04", "title": "Fair"}),
        ] {
            run(&mut s, "visual.add_event", with(&at, p));
        }
        // the mark gives what the command takes
        let marked = |s: &Session| -> Vec<Value> {
            let fonts = bicraft_render::FontBook::bundled_only();
            let o = bicraft_render::RenderOptions {
                system_fonts: false,
                hits: true,
                ..Default::default()
            };
            let none = HashMap::<String, Vec<u8>>::new();
            let img = bicraft_render::render_page(&s.snapshot(), 0, &none, &fonts, &o).unwrap();
            let menus = img.hits.iter().filter_map(|h| match &h.action {
                HitAction::Menu(m) if m["kind"] == "event" => m["events"].as_array().cloned(),
                _ => None,
            });
            menus.flatten().collect()
        };
        let all = marked(&s);
        assert_eq!(all.len(), 3, "{all:?}");
        assert_eq!(all[0]["title"], "Fair");
        assert!(
            all[0]["date"].as_str().unwrap().starts_with("2025-01-07"),
            "{all:?}"
        );
        // two have that title
        let both = with(&at, json!({"event": "Fair", "title": "Winter fair"}));
        let e = s.execute("visual.edit_event", &both).unwrap_err();
        assert!(e.contains("2025-01-07") && e.contains("2025-03-04"), "{e}");
        let steps = |s: &mut Session| {
            run(s, "edit.history", json!({}))["undo"]
                .as_array()
                .unwrap()
                .len()
        };
        let before = steps(&mut s);
        run(
            &mut s,
            "visual.edit_event",
            with(
                &at,
                json!({"event": "Fair", "on": "2025-01-07", "title": "Winter fair", "end": "2025-01-09", "kind": ""}),
            ),
        );
        assert_eq!(steps(&mut s), before + 1);
        let marks = drawn(&s, &at);
        assert_eq!(marks[0][0].1, "Winter fair", "{marks:?}");
        assert!(format!("{:?}", marks[0]).contains('–') && !format!("{:?}", marks[0]).contains("Shop"));
        assert_eq!(marks.len(), 3);
        run(
            &mut s,
            "visual.remove_event",
            with(&at, json!({"event": "Outage"})),
        );
        let left = drawn(&s, &at);
        assert!(
            left.len() == 2 && !format!("{left:?}").contains("Outage"),
            "{left:?}"
        );
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert!(format!("{:?}", drawn(&s, &at)).contains("Shop"));
        for (id, p, why) in [
            (
                "visual.remove_event",
                json!({"event": "Strike"}),
                "no event titled",
            ),
            (
                "visual.remove_event",
                json!({"event": "Fair", "on": "2025-02-03"}),
                "2025-03-04",
            ),
            (
                "visual.edit_event",
                json!({"event": "Outage", "title": " "}),
                "empty",
            ),
            (
                "visual.edit_event",
                json!({"event": "Outage", "end": "2025-01-03"}),
                "before",
            ),
            (
                "visual.edit_event",
                json!({"event": "Outage", "title": "Outage"}),
                "nothing changes",
            ),
        ] {
            let e = s.execute(id, &with(&at, p)).unwrap_err();
            assert!(e.contains(why), "{e}");
        }
    }
}

/// On a level of a hierarchy the days of the axis are those of its table.
#[test]
fn events_stand_on_a_level_of_a_hierarchy() {
    let (mut s, _) = shop("en-US");
    events_table(&mut s);
    for (name, level) in [("Months", "Month"), ("Days", "Day")] {
        run(
            &mut s,
            "hierarchy.add",
            json!({"table": "Calendar", "name": name, "levels": [level]}),
        );
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": GUID, "x": 10, "y": 10, "width": 800, "height": 300,
                   "fields": [{"role": "axis", "hierarchy": name, "table": "Calendar"}, {"role": "value", "field": "[Total]"}]}),
        );
        let at = json!({"page": page, "visual": v["visual"]});
        run(
            &mut s,
            "visual.set_events",
            with(&at, serde_json::from_str(NAMED).unwrap()),
        );
        let marks = drawn(&s, &at);
        assert!(format!("{marks:?}").contains("Campaign"), "{level}: {marks:?}");
    }
}

#[test]
fn an_event_that_cannot_be_added_changes_nothing_and_says_why() {
    let (mut s, at) = shop("en-US");
    // a table loaded from a query
    run(
        &mut s,
        "table.import",
        json!({"name": "Log", "m": "let S = Table.FromRecords({[Date = #date(2025, 1, 5), Title = \"Fair\"]}), T = Table.TransformColumnTypes(S, {{\"Date\", type date}, {\"Title\", type text}}), F = Table.SelectRows(T, each true) in F"}),
    );
    run(&mut s, "visual.set_events", with(&at, json!({"table": "Log"})));
    assert_eq!(drawn(&s, &at).len(), 1);
    let model = s.model.clone();
    let refused = |s: &mut Session, id: &str, p: Value, why: &str| {
        let e = s.execute(id, &p).unwrap_err();
        assert!(e.contains(why), "{e}");
        assert_eq!(s.model, model);
    };
    let event = json!({"date": "2025-02-03", "title": "Fair"});
    refused(
        &mut s,
        "visual.add_event",
        with(&at, event),
        "loaded from its source",
    );
    for (p, why) in [
        (json!({"date": "2025-02-31", "title": "x"}), "not a date"),
        (json!({"date": "3 Feb", "title": "x"}), "not a date"),
        (
            json!({"date": "2025-02-03", "end": "2025-02-01", "title": "x"}),
            "before",
        ),
        (json!({"date": "2025-02-03", "title": " "}), "empty"),
    ] {
        refused(&mut s, "visual.add_event", with(&at, p), why);
    }
    refused(
        &mut s,
        "visual.set_events",
        with(&at, json!({"table": "Sales"})),
        "give `title`",
    );
    refused(
        &mut s,
        "visual.set_events",
        with(
            &at,
            json!({"table": "Sales", "date": "Country", "title": "Country"}),
        ),
        "does not hold dates",
    );
    let page = at["page"].clone();
    let other = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "lineChart", "x": 0, "y": 320, "width": 300, "height": 200, "fields": []}),
    );
    let p = json!({"page": page, "visual": other["visual"], "date": "2025-02-03", "title": "x"});
    refused(&mut s, "visual.add_event", p, "is not a BIcraft Line / Area+");
}

/// A filter of the visual by a measure that hides the first date leaves the events, which come with the first date it
/// keeps (G1241): `ALLSELECTED` goes back to the dates that the visual shows.
#[test]
fn a_filter_that_hides_the_first_date_leaves_the_events() {
    let (mut s, at) = shop("en-US");
    events_table(&mut s);
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": at["page"], "visual_type": GUID, "x": 10, "y": 320, "width": 800, "height": 300,
               "fields": [{"role": "axis", "field": "Calendar[Day]"}, {"role": "value", "field": "[Total]"}]}),
    );
    let at = json!({"page": at["page"], "visual": v["visual"]});
    run(
        &mut s,
        "visual.set_events",
        with(&at, serde_json::from_str(NAMED).unwrap()),
    );
    let days = |s: &Session| -> Vec<Value> {
        let snap = s.snapshot();
        let l = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
        let v = l.iter().find(|x| x["name"] == at["visual"]).unwrap();
        let rows = v["data"]["rows"].as_array().unwrap();
        rows.iter().map(|r| r[0].clone()).collect()
    };
    let (all, marks) = (days(&s), drawn(&s, &at));
    assert!(!marks.is_empty());
    let over = json!({"field": "[Total]", "op": ">", "value": 25});
    run(&mut s, "visual.filter", with(&at, over));
    let left = days(&s);
    assert!(!left.is_empty() && !left.contains(&all[0]), "{left:?}");
    assert_eq!(drawn(&s, &at), marks);
}
