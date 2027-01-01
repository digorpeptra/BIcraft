//! `report.live_refresh`: where it is kept, what of Desktop's own page refresh is followed, and when a source that failed is asked again.

use std::time::Duration;

use serde_json::{Value, json};

use super::*;
use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn report() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    s
}

#[test]
fn it_is_kept_with_the_report_beside_what_others_wrote() {
    let mut s = report();
    let theirs = json!([{"name": "Theirs", "value": "x"}]);
    s.report
        .as_mut()
        .unwrap()
        .extra
        .insert("annotations".into(), theirs.clone());
    let of = |s: &Session| {
        let r = s.report.as_ref().unwrap();
        (
            of_report(r),
            r.pages
                .iter()
                .find(|p| p.display_name == "Main")
                .and_then(of_page),
        )
    };
    assert_eq!(of(&s), (None, None));
    let set = run(
        &mut s,
        "report.live_refresh",
        json!({"page": "Main", "seconds": 30}),
    );
    assert_eq!(set["changed"], true);
    assert!(set["note"].as_str().unwrap().contains("view.set_direct_query"));
    run(&mut s, "report.live_refresh", json!({"seconds": 600}));
    let dir = TempDir::new("live-refresh");
    let path = dir.path().join("r.pbip");
    run(&mut s, "file.save_as", json!({"path": path}));
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path}));
    assert_eq!(of(&again), (Some(600), Some(30)));
    let shown = again.snapshot();
    let pages = shown["report"]["pages"].as_array().unwrap();
    assert!(pages.iter().any(|p| p["live_refresh"] == 30), "{pages:?}");
    run(&mut again, "report.live_refresh", json!({"seconds": 0}));
    assert_eq!(again.report.as_ref().unwrap().extra["annotations"], theirs);
    run(&mut again, "edit.undo", json!({}));
    assert_eq!(of(&again), (Some(600), Some(30)));
    for wrong in [
        json!({}),
        json!({"seconds": -1}),
        json!({"seconds": 86_401}),
        json!({"seconds": 1, "page": "nope"}),
    ] {
        assert!(again.execute("report.live_refresh", &wrong).is_err(), "{wrong}");
    }
}

/// Desktop's own card is followed where it says an interval, and stays as it is; what BIcraft was told wins, a refusal too.
#[test]
fn the_page_refresh_of_desktop_is_followed_and_never_written() {
    let mut s = report();
    let card = |show: &str, kind: &str, duration: &str| {
        let literal = |t: String| json!({"expr": {"Literal": {"Value": t}}});
        json!({"pageRefresh": [{"properties": {
            "show": literal(show.into()), "refreshType": literal(format!("'{kind}'")),
            "duration": literal(format!("'{duration}'"))}}]})
    };
    let mut page = s.report.as_ref().unwrap().pages[0].clone();
    for (objects, every) in [
        (card("true", "APR", "00:00:05"), Some(5)),
        (card("true", "APR", "00:30:00"), Some(1_800)),
        (card("true", "APR", "1.01:00:00"), Some(MAX_SECONDS)),
        (card("false", "APR", "00:00:05"), None),
        // (a measure it watches says when: `a_page_is_read_again_when_its_measure_changes`)
        (card("true", "CDM", "00:00:05"), None),
        (card("true", "APR", "00:00:00"), None),
        (card("true", "APR", "999999999999999999.00:00:05"), None),
        (card("true", "APR", "often"), None),
    ] {
        page.extra.insert("objects".into(), objects.clone());
        assert_eq!(of_page(&page), every, "{objects}");
    }
    let on = card("true", "APR", "00:00:05");
    let first = &mut s.report.as_mut().unwrap().pages[0];
    first.extra.insert("objects".into(), on.clone());
    let name = first.name.clone();
    for (seconds, every) in [(60, Some(60)), (0, None)] {
        run(
            &mut s,
            "report.live_refresh",
            json!({"page": name, "seconds": seconds}),
        );
        let page = &s.report.as_ref().unwrap().pages[0];
        assert_eq!(of_page(page), every);
        assert_eq!(page.extra["objects"], on);
    }
}

/// A network that failed is tried again soon, a statement that had all its time only after as long; a refusal is not.
#[test]
fn a_source_that_failed_is_asked_again_after_a_while() {
    use crate::direct_query::retry_after;
    let most = Duration::from_secs(300);
    let soon = retry_after(true, Duration::from_secs(1), most).unwrap();
    assert!(soon < most);
    for network in [false, true] {
        assert_eq!(retry_after(network, most, most), Some(most));
    }
    assert_eq!(retry_after(false, Duration::from_secs(1), most), None);
}
