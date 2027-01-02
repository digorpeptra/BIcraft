//! Auto-recovery in the desktop shell (docs/dev/recovery.md): edits journaled by the window's own
//! engine source, a crash (the session dropped without a save), the start screen listing the
//! file, and the prompt recovering the edits after the file is opened again.

use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::{Temp, harness, shop, wait};

#[test]
fn a_crash_leaves_edits_the_next_window_recovers() {
    let dir = Temp::new("recovery");
    let (path, _) = shop(dir.path());
    let rec = dir.path().join("recovery");
    // the first window edits the project, then goes without a save
    {
        let mut app = crate::app_with("en-US", None, Some(rec.clone()));
        app.open_path(&path);
        let mut h = harness(app, (1280.0, 800.0));
        wait(&mut h, "the file", |a| a.loaded.is_some());
        let table = h.state().loaded.as_ref().unwrap().snap["model"]["tables"][0]["name"]
            .as_str()
            .unwrap()
            .to_string();
        h.state_mut().run(
            bicraft_ui::actions::Call {
                id: "measure.add",
                params: json!({"table": table, "name": "Kept", "expression": "1"}),
            },
            bicraft_ui::app::Then::Nothing,
        );
        wait(&mut h, "the edit", |a| {
            a.loaded
                .as_ref()
                .is_some_and(|l| l.snap.pointer("/recovery/edits") == Some(&json!(1)))
        });
        h.get_by_label("Recovery: 1 edit");
    }
    // the window's source thread lets its session go when the window does
    let cfg = bicraft_engine::RecoveryConfig::new(&rec);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while bicraft_engine::recovery_offers(&cfg).is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "the journal was never released"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    // the next start: File > Home lists the file; opening it shows the prompt
    let app = crate::app_with("en-US", None, Some(rec.clone()));
    let mut h = harness(app, (1280.0, 800.0));
    wait(&mut h, "the start screen", |a| a.backstage.is_some());
    h.get_by_label("Recover unsaved changes");
    h.get_by_label("shop.pbip");
    h.get_all_by_label("Open")
        .max_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x))
        .unwrap()
        .click();
    wait(&mut h, "the offer", |a| {
        a.loaded.as_ref().is_some_and(|l| {
            l.snap
                .pointer("/recovery/offers")
                .and_then(Value::as_array)
                .is_some_and(|o| o.len() == 1)
        })
    });
    h.step();
    h.get_by_label("Recover").click();
    wait(&mut h, "the recovered edit", |a| {
        a.loaded
            .as_ref()
            .is_some_and(|l| l.snap.to_string().contains("\"Kept\""))
    });
    assert_eq!(h.state().status, "Recovered 1 edit");
    assert!(bicraft_engine::recovery_offers(&cfg).is_empty());
}

/// A model never saved, left by a crash, is recovered from the start screen with no document
/// open: it comes back in a new tab of its own, with no file until Save As.
#[test]
fn a_never_saved_model_is_recovered_into_a_new_tab() {
    let dir = Temp::new("recovery-untitled");
    let rec = dir.path().join("recovery");
    let cfg = bicraft_engine::RecoveryConfig::new(&rec);
    {
        let mut lost = bicraft_engine::Session::new();
        lost.set_recovery(Some(cfg.clone()));
        lost.execute("model.new", &json!({"name": "Draft"})).unwrap();
        lost.execute(
            "table.add",
            &json!({"name": "T", "partition": {"source_type": "calculated", "expression": "{1}"}}),
        )
        .unwrap();
    }
    assert_eq!(bicraft_engine::recovery_offers(&cfg).len(), 1);
    let app = crate::app_with("en-US", None, Some(rec.clone()));
    let mut h = harness(app, (1280.0, 800.0));
    wait(&mut h, "the start screen", |a| a.backstage.is_some());
    assert!(!h.state().has_doc());
    h.get_by_label("Draft");
    h.get_by_label("Recover").click();
    wait(&mut h, "the recovered model", |a| {
        a.loaded
            .as_ref()
            .is_some_and(|l| l.snap.to_string().contains("\"T\""))
    });
    let s = h.state().loaded.as_ref().unwrap().snap.clone();
    assert_eq!(s.pointer("/source/kind"), Some(&json!("none")), "{}", s["source"]);
    assert_eq!(h.state().doc_tabs().0.len(), 1);
    assert_eq!(h.state().doc_tabs().0[0].0, "Draft");
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
    assert!(bicraft_engine::recovery_offers(&cfg).is_empty());
}

/// A file another running instance holds unsaved edits to is listed on the start screen with
/// that instance (its process id), with nothing to open or recover there.
#[test]
fn the_start_screen_names_the_instance_holding_a_journal() {
    let dir = Temp::new("recovery-held");
    let (path, _) = shop(dir.path());
    let rec = dir.path().join("recovery");
    let cfg = bicraft_engine::RecoveryConfig::new(&rec);
    let mut other = bicraft_engine::Session::new();
    other.set_recovery(Some(cfg.clone()));
    other.execute("file.open", &json!({"path": path})).unwrap();
    let table = other.model.as_ref().unwrap().tables[0].name.clone();
    other
        .execute(
            "measure.add",
            &json!({"table": table, "name": "Held", "expression": "1"}),
        )
        .unwrap();
    // its holder file as another process writes it
    let owner = other.recovery_journal().unwrap().with_extension("owner.json");
    let mut holder: Value = serde_json::from_str(&std::fs::read_to_string(&owner).unwrap()).unwrap();
    holder["pid"] = json!(4242);
    holder["started_ms"] = json!(1_780_000_000_000_u64);
    std::fs::write(&owner, holder.to_string()).unwrap();
    assert!(bicraft_engine::recovery_offers(&cfg).is_empty());
    let app = crate::app_with("en-US", None, Some(rec.clone()));
    let mut h = harness(app, (1280.0, 800.0));
    wait(&mut h, "the start screen", |a| a.backstage.is_some());
    h.get_by_label("shop.pbip");
    h.get_by_label_contains("Open in another running BIcraft (process 4242");
    assert!(h.query_by_label("Recover").is_none());
    drop(other);
}

/// The unsaved edits of a window that goes are offered to the one that has the file open too, without opening it
/// again; over unsaved edits of its own, once they are saved.
#[test]
fn the_edits_of_another_window_are_offered_once_it_is_gone() {
    let dir = Temp::new("recovery-freed");
    let (path, _) = shop(dir.path());
    let rec = dir.path().join("recovery");
    let cfg = bicraft_engine::RecoveryConfig::new(&rec);
    let add = |name: &str| json!({"table": "Sales", "name": name, "expression": "1"});
    let other = || {
        let mut other = bicraft_engine::Session::new();
        other.set_recovery(Some(cfg.clone()));
        other.execute("file.open", &json!({"path": path})).unwrap();
        other.execute("measure.add", &add("Theirs")).unwrap();
        other
    };
    let offers = |a: &bicraft_ui::App| {
        a.loaded.as_ref().map_or(0, |l| {
            let offers = l.snap.pointer("/recovery/offers").and_then(Value::as_array);
            offers.map_or(0, Vec::len)
        })
    };
    let first = other();
    let mut app = crate::app_with("en-US", None, Some(rec.clone()));
    app.open_path(&path);
    let mut h = harness(app, (1280.0, 800.0));
    wait(&mut h, "the file", |a| a.loaded.is_some());
    assert_eq!(offers(h.state()), 0);
    drop(first);
    wait(&mut h, "the offer", |a| offers(a) == 1);
    h.step();
    h.get_by_label("Discard").click();
    wait(&mut h, "no offer", |a| offers(a) == 0);

    let second = other();
    let run = |h: &mut egui_kittest::Harness<'_, bicraft_ui::App>, id, params| {
        let call = bicraft_ui::actions::Call { id, params };
        h.state_mut().run(call, bicraft_ui::app::Then::Nothing);
    };
    run(&mut h, "measure.add", add("Mine"));
    wait(&mut h, "its own edit", |a| {
        a.loaded
            .as_ref()
            .is_some_and(|l| l.snap.to_string().contains("\"Mine\""))
    });
    drop(second);
    wait(&mut h, "the second offer", |a| offers(a) == 1);
    h.step();
    assert!(h.query_by_label("Recover").is_none(), "asked over unsaved edits");
    run(&mut h, "file.save", json!({}));
    wait(&mut h, "the save", |a| {
        a.loaded
            .as_ref()
            .is_some_and(|l| l.snap["dirty"]["model"] == json!(false))
    });
    h.step();
    h.get_by_label("Recover").click();
    wait(&mut h, "both edits", |a| {
        a.loaded.as_ref().is_some_and(|l| {
            let text = l.snap.to_string();
            text.contains("\"Mine\"") && text.contains("\"Theirs\"")
        })
    });
}
