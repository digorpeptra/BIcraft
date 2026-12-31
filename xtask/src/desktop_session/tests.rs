use std::collections::BTreeSet;

use bicraft_engine::Session;
use serde_json::{Value, json};

use super::answers::{form, moved, read, replayed};
use super::*;

/// The project's model in a session, without its ledger, which no question reads.
fn session() -> Session {
    let mut s = Session::default();
    for c in questions_model().0 {
        if c["params"]["name"] != "Ledger" {
            run(&mut s, c["command"].as_str().unwrap(), &c["params"]);
        }
    }
    s
}

fn run(s: &mut Session, command: &str, params: &Value) -> Value {
    s.execute(command, params)
        .unwrap_or_else(|e| panic!("{command} {params}: {e}"))
}

/// The table of the page `Under a role`, seen by the role.
fn role_answers(s: &mut Session) -> Vec<(String, Value)> {
    run(
        s,
        "view.interact",
        &json!({"action": "view_as", "roles": ["Reader"]}),
    );
    let q = "EVALUATE ADDCOLUMNS(VALUES(Ask[Id]), \"a\", [Answer])";
    let v = run(s, "dax.evaluate", &json!({"query": q}));
    let rows = v["results"][0]["rows"].as_array().unwrap().clone();
    rows.iter()
        .map(|r| (r["Ask[Id]"].as_str().unwrap().to_owned(), r["[a]"].clone()))
        .collect()
}

/// What `check` calls BIcraft's answer is the one it gives, each question asked by itself; and the
/// questions asked together, in one query, get the same.
#[test]
fn bicraft_answers_as_the_session_says() {
    let mut s = session();
    let all = questions::all();
    let mut ours = serde_json::Map::new();
    let results: Vec<Value> = questions::for_replay(&all)
        .as_array()
        .unwrap()
        .iter()
        .map(|q| match s.execute("dax.evaluate", &json!({"query": q})) {
            Ok(v) => json!({"results": v["results"]}),
            Err(_) => json!({"error": true}),
        })
        .collect();
    for (id, a) in replayed(&all, &json!({"queries": results})) {
        ours.insert(id, json!(a));
    }
    for needed in [Needed::Release, Needed::Good] {
        let v = run(
            &mut s,
            "dax.evaluate",
            &json!({"query": questions::together(&all, needed)}),
        );
        for r in v["results"][0]["rows"].as_array().unwrap() {
            assert_eq!(ours.get(r["[Id]"].as_str().unwrap()), Some(&r["[Answer]"]), "{r}");
        }
    }
    ours.extend(role_answers(&mut s));
    let moved = moved(&all, &Value::Object(ours));
    assert!(moved.is_empty(), "{}", moved.join("\n"));
}

/// The report has nothing to correct: every field, filter and visual of BIcraft's is known.
#[test]
fn the_pages_are_valid() {
    let mut s = session();
    let v = run(&mut s, "report.validate", &json!({}));
    assert!(v["valid"] == true && v["issues"] == json!([]), "{v}");
}

/// Each of BIcraft's visuals is on its page, a new one too, and the map is given towns it finds:
/// on names that are no places it would draw nothing to look at.
#[test]
fn every_own_visual_has_something_to_draw() {
    let mut s = session();
    let own = run(&mut s, "report.custom_visuals", &json!({}));
    let mut pages = s.report.as_ref().unwrap().pages.iter();
    let page = pages.find(|p| p.display_name == super::pages::OWN).unwrap();
    let shown: BTreeSet<&str> = page
        .visuals
        .iter()
        .filter_map(|v| v.visual_type.as_deref())
        .collect();
    for v in own["bicraft"].as_array().unwrap() {
        assert!(shown.contains(v["guid"].as_str().unwrap()), "{}", v["name"]);
    }
    let r = run(
        &mut s,
        "report.render",
        &json!({"page": super::pages::OWN, "system_fonts": false, "text_dump": true}),
    );
    let texts = r["pages"][0]["texts"].as_array().unwrap();
    let texts: Vec<&str> = texts.iter().filter_map(|t| t["t"].as_str()).collect();
    assert!(texts.iter().any(|t| t.contains("Vienna")), "{texts:?}");
    assert!(!texts.iter().any(|t| t.contains("not found")), "{texts:?}");
}

/// Answers copied from a grid, exported, refused, without a row or given by a letter are found
/// under the ids of their questions.
#[test]
fn a_filled_form_is_read() {
    let all = questions::all();
    let empty = form(&all);
    assert!(read(&all, &empty).is_empty(), "an empty form has no answer");
    let put = |text: String, title: &str, pasted: &str| {
        let head = format!("== {title}\n");
        assert_eq!(text.matches(&head).count(), 1, "{title}");
        text.replace(&head, &format!("{head}{pasted}\n"))
    };
    let mut text = put(
        empty.replace("Desktop version =", "Desktop version = 2.0"),
        "Before the release",
        "[Id]\t[Answer]\r\nG742-days\t732\r\nG742-by-month\t=2 1=1",
    );
    text = put(text, "Under the role Reader", "Id,Answer\nG901-sum,\"1,5\"");
    text = put(
        text,
        "G820",
        "Query (1, 23) The arithmetic operation has overflowed.",
    );
    text = put(text, "G869", "[v]\n4");
    text = put(text, "G888", "'Cat'[Name]\t[n]");
    text = text.replace("\nG742-V1 =\n", "\nG742-V1 = b, no such row\n");
    let got = read(&all, &text);
    for (id, want) in [
        ("Desktop version", "2.0"),
        ("G742-days", "732"),
        ("G742-by-month", "=2 1=1"),
        ("G901-sum", "1,5"),
        ("G820", questions::REFUSED),
        ("G869", "4"),
        ("G888", "columns: Cat[Name], [n]"),
        ("G742-V1", "b, no such row"),
    ] {
        assert_eq!(got.get(id).map(String::as_str), Some(want), "{id}");
    }
}

/// Two entries of one name would hide one another in the form, two alike answers of a question one
/// of their meanings.
#[test]
fn names_and_foreseen_answers_are_told_apart() {
    let mut ids = BTreeSet::new();
    let (all, role) = (questions::all(), questions::under_a_role());
    for q in all.iter().chain(&role) {
        assert!(ids.insert(q.id), "{}", q.id);
        let answers: BTreeSet<_> = q.others.iter().map(|(a, _)| a).collect();
        assert_eq!(answers.len(), q.others.len(), "{}", q.id);
    }
    for l in pages::looks() {
        assert!(ids.insert(l.id), "{}", l.id);
        let letters: String = l.choices.iter().map(|(c, _, _)| c).collect();
        assert!("ABC".starts_with(&letters) && letters.len() > 1, "{}", l.id);
    }
}
