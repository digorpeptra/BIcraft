//! A report opened again shows what it last showed, before its data is read (`local.rs`).

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use bicraft_engine::Session;
use bicraft_engine::watch::data_pending;
use bicraft_ui::source::{Origin, Request, Update, Worker};
use serde_json::{Value, json};

use crate::local::{Part, publish_behind};

use super::{Shop, Temp, build_shop, visual};

/// The fixture as a PBIX, whose rows are in the file.
fn pbix(dir: &Path) -> (std::path::PathBuf, Shop) {
    let mut s = Session::new();
    let names = build_shop(&mut s);
    let path = dir.join("shop.pbix");
    s.execute("file.save_as", &json!({"path": path})).unwrap();
    (path, names)
}

/// The snapshots of the file at `path` until every visual has its data, `asked` sent then; the window is closed
/// once they were answered.
fn visit(path: &Path, asked: &[Value]) -> Vec<Arc<Value>> {
    let (woken, wakes) = std::sync::mpsc::channel();
    let woken = std::sync::Mutex::new(woken);
    let notify = Arc::new(move || {
        let _ = woken.lock().unwrap().send(());
    });
    let origin = Origin::Local {
        path: path.to_path_buf(),
        lang: "en-US".into(),
    };
    let worker = Worker::start(origin, notify, &crate::shell_with(None, None).start_source);
    let mut came: Vec<Arc<Value>> = Vec::new();
    let mut left = asked.len();
    let mut sent = false;
    while left > 0 || came.last().is_none_or(|s| data_pending(s)) {
        assert!(
            wakes.recv_timeout(Duration::from_secs(60)).is_ok(),
            "nothing more after {}",
            came.len()
        );
        for u in worker.poll() {
            match u {
                Update::Snapshot(l) => came.push(l.snap),
                Update::Interacted(r) => {
                    r.unwrap();
                    left -= 1;
                }
                Update::Error(e) => panic!("{e}"),
                _ => {}
            }
        }
        if !sent && came.last().is_some_and(|s| !data_pending(s)) {
            asked
                .iter()
                .for_each(|a| worker.send(Request::Interact(a.clone())));
            sent = true;
        }
    }
    drop(worker);
    // the process waits for the same when its window closes
    crate::local::finish(Duration::from_secs(30));
    came
}

#[test]
fn a_report_opens_again_on_the_page_and_the_values_it_was_left_with() {
    let dir = Temp::new("last-state");
    let (path, names) = pbix(dir.path());
    let bytes = std::fs::read(&path).unwrap();
    let first = visit(&path, &[]);
    assert!(
        visual(Some(&first[0]), &names.card)["data"].is_null(),
        "nothing is known of it"
    );
    let toys =
        json!({"action": "slicer_toggle", "page": names.page, "visual": names.slicer, "value": "Toys"});
    visit(&path, &[toys]);

    let again = visit(&path, &[]);
    let (opened, last) = (&again[0], again.last().unwrap());
    let card = |s: &Value| visual(Some(s), &names.card)["data"].clone();
    assert_eq!(card(opened)["kept"], true, "{}", card(opened));
    assert_eq!(card(opened)["rows"], json!([[5]]), "the total of Toys");
    assert_eq!(card(opened)["rows"], card(last)["rows"]);
    assert!(card(last)["kept"].is_null());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

/// Closed on its first snapshot, before a value was computed, a report loses nothing of what it had kept.
#[test]
fn a_window_closed_before_its_values_come_leaves_those_kept() {
    let dir = Temp::new("closed-early");
    let (path, names) = pbix(dir.path());
    visit(&path, &[]);
    for _ in 0..2 {
        let (woken, wakes) = std::sync::mpsc::channel();
        let woken = std::sync::Mutex::new(woken);
        let notify = Arc::new(move || {
            let _ = woken.lock().unwrap().send(());
        });
        let origin = Origin::Local {
            path: path.clone(),
            lang: "en-US".into(),
        };
        let worker = Worker::start(origin, notify, &crate::shell_with(None, None).start_source);
        let first = loop {
            wakes.recv_timeout(Duration::from_secs(60)).unwrap();
            let snap = worker.poll().into_iter().find_map(|u| match u {
                Update::Snapshot(l) => Some(l.snap),
                _ => None,
            });
            if let Some(s) = snap {
                break s;
            }
        };
        assert_eq!(visual(Some(&first), &names.card)["data"]["kept"], true);
        drop(worker);
        crate::local::finish(Duration::from_secs(30));
    }
}

/// What nobody waits for stops when the window asks for something, and sends nothing half made.
#[test]
fn a_request_goes_before_the_data_loaded_behind() {
    use bicraft_ui::source::{Link, Running, StartSource};
    let dir = Temp::new("goes-first");
    let (path, _) = pbix(dir.path());
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    // the worker's side of the channels, held here
    let held: Rc<RefCell<Option<Link>>> = Rc::default();
    let into = Rc::clone(&held);
    let start: StartSource = Box::new(move |_, link| {
        *into.borrow_mut() = Some(link);
        Running::Failed
    });
    let origin = Origin::Local {
        path,
        lang: "en-US".into(),
    };
    let worker = Worker::start(origin, Arc::new(|| {}), &start);
    let link = held.borrow_mut().take().unwrap();
    let mut seq = 0;
    worker.send(Request::Reload);
    let left = publish_behind(&mut s, Part::Rest, &mut seq, &link);
    assert!(left.is_some() && worker.poll().is_empty(), "{left:?}");
    assert!(!s.is_cancelled(), "the session is the request's");
    link.asked.store(false, Ordering::SeqCst);
    publish_behind(&mut s, Part::Rest, &mut seq, &link);
    assert!(matches!(worker.poll().as_slice(), [Update::Snapshot(_)]));
}
