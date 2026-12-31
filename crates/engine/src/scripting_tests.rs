//! How many times a command starts a script, and how it ends one, with the tests' stand-in for
//! Python (`testsupport/script_stand_in.rs`): real interpreters run in `tests/model/scripts_tests.rs`.

use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::Session;
use crate::tempdir::TempDir;

#[path = "../../../testsupport/script_stand_in.rs"]
mod script_stand_in;
use script_stand_in::{alive, home, starts};

thread_local! {
    /// The Python home directory of this thread's sessions.
    pub(super) static HOME: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// The folder of a test whose sessions run the stand-in as Python; `None` without one.
fn folder(name: &str) -> Option<TempDir> {
    let dir = TempDir::new(name);
    let found = home(&dir)?;
    HOME.with(|h| *h.borrow_mut() = Some(found));
    Some(dir)
}

fn session() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "M"})).unwrap();
    s
}

/// An M text literal of a script.
fn script(lines: &[String]) -> String {
    crate::query_preview::m_text(&lines.join("\n"))
}

fn preview(s: &mut Session, m: &str, more: Value) -> Result<Value, String> {
    let mut p = json!({"expression": m, "allow_connectors": ["python"]});
    for (k, v) in more.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("query.preview", &p)
}

/// One preview starts its script once: when it leaves a table, when the rows hold nested tables
/// (shown as `[Table]` by a second evaluation), when its input reads the clock, when
/// error values are explained and when it fails;
/// the next preview starts it again.
#[test]
fn a_preview_starts_its_script_once() {
    let Some(dir) = folder("engine-script-once") else {
        return;
    };
    let mut s = session();
    let log = dir.join("log");
    let note = format!("log {}", log.display());
    let good = script(&[note.clone(), "frame t|int|7".into()]);
    let table = format!("Python.Execute({good}){{[Name = \"t\"]}}[Value]");
    let v = preview(&mut s, &table, json!({})).unwrap();
    assert_eq!((v["rows"].clone(), starts(&log)), (json!([[7]]), 1));
    preview(&mut s, &table, json!({})).unwrap();
    assert_eq!(starts(&log), 2, "another preview reads its sources again");
    let frames = format!("Python.Execute({good}, [now = #table({{\"at\"}}, {{{{DateTime.LocalNow()}}}})])");
    let v = preview(&mut s, &frames, json!({})).unwrap();
    assert_eq!((v["rows"].clone(), starts(&log)), (json!([["t", "[Table]"]]), 3));
    // the reasons of the rows' error values are sought by a reading of their own
    let wrong = format!("Table.AddColumn({frames}, \"no\", each error \"none\")");
    let v = preview(&mut s, &wrong, json!({"explain": true})).unwrap();
    assert_eq!(
        (v["errors"][0]["count"].clone(), starts(&log)),
        (json!(1), 4),
        "{v}"
    );
    let bad = format!("Python.Execute({})", script(&[note, "fail broken".into()]));
    let e = preview(&mut s, &bad, json!({})).unwrap_err();
    assert!(e.contains("broken") && starts(&log) == 5, "{e}: {}", starts(&log));
}

/// A preview past its limit answers soon after it, its script started once and stopped with the
/// program it had started.
#[test]
fn a_preview_past_its_limit_stops_its_script_once() {
    let Some(dir) = folder("engine-script-limit") else {
        return;
    };
    let mut s = session();
    let (log, beat) = (dir.join("log"), dir.join("beat"));
    let slow = script(&[
        format!("log {}", log.display()),
        format!("leave 30000 {}", beat.display()),
        "sleep 30000".into(),
    ]);
    let start = Instant::now();
    let e = preview(
        &mut s,
        &format!("Python.Execute({slow})"),
        json!({"timeout_ms": 2000}),
    )
    .unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(12), "{:?}", start.elapsed());
    assert!(e.contains("ran longer than"), "{e}");
    assert_eq!(starts(&log), 1);
    assert!(beat.exists() && !alive(&beat));
}

/// A cancelled preview stops its script and the program it had started.
#[test]
fn a_cancelled_preview_stops_its_script() {
    let Some(dir) = folder("engine-script-cancel") else {
        return;
    };
    let mut s = session();
    let beat = dir.join("beat");
    let slow = script(&[format!("leave 30000 {}", beat.display()), "sleep 30000".into()]);
    let flag = Arc::new(AtomicBool::new(false));
    let raised = {
        let (beat, flag) = (beat.clone(), Arc::clone(&flag));
        std::thread::spawn(move || {
            let begun = Instant::now();
            while !beat.exists() && begun.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(10));
            }
            flag.store(true, Ordering::Relaxed);
        })
    };
    let p = json!({"expression": format!("Python.Execute({slow})"), "allow_connectors": ["python"]});
    let start = Instant::now();
    let e = s
        .execute_with_cancel("query.preview", &p, Some(flag))
        .unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(12), "{:?}", start.elapsed());
    assert!(e.contains(crate::CANCELLED), "{e}");
    raised.join().unwrap();
    assert!(beat.exists() && !alive(&beat));
}

/// A refresh starts once a script two of its tables read.
#[test]
fn a_refresh_starts_a_shared_script_once() {
    let Some(dir) = folder("engine-script-refresh") else {
        return;
    };
    let mut s = session();
    let log = dir.join("log");
    let both = script(&[
        format!("log {}", log.display()),
        "frame a|int|7".into(),
        "frame b|int|8".into(),
    ]);
    for t in ["a", "b"] {
        let m = format!("Python.Execute({both}){{[Name = \"{t}\"]}}[Value]");
        s.execute(
            "table.import",
            &json!({"name": t, "m": m, "allow_connectors": ["python"]}),
        )
        .unwrap();
    }
    let path = dir.join("M.pbip");
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    let before = starts(&log);
    let v = s
        .execute("model.refresh", &json!({"allow_connectors": ["python"]}))
        .unwrap();
    assert_eq!(starts(&log), before + 1, "{v}");
}
