//! What a window that follows a session shows of it (docs/dev/browser-app.md, "The page of the view command"):
//! the wait before a lost server is asked again, a server newer than the window, the last
//! command with its time and error, and what another caller just changed.

use egui::accesskit::Role;
use egui_kittest::kittest::NodeT as _;

use super::backstage_tests::{engine_shell, steps, wait};
use super::*;
use crate::reading::Chrome;
use crate::shell::OpenSlot;

/// A window on a server's workspace showing `snap`, and the link its source sends through.
fn connected(snap: Value) -> (Harness<'static, App>, Rc<RefCell<Option<Link>>>) {
    let link: Rc<RefCell<Option<Link>>> = Default::default();
    let keep = link.clone();
    let mut shell = Shell::new(Caps::BROWSER, move |_origin, l| {
        l.send(Update::Snapshot(loaded(snap.clone())));
        *keep.borrow_mut() = Some(l);
        Running::Driven(Box::new(Idle))
    });
    // two hours ahead of UTC
    shell.local_offset = Some(Box::new(|_| Some(120)));
    let mut app = App::new("en-US", shell);
    app.open_origin(Origin::Workspace {
        ws: "w".into(),
        file: "a.pbip".into(),
    });
    let mut h = harness(app, (1200.0, 700.0));
    h.step();
    h.step();
    (h, link)
}

fn send(h: &mut Harness<'_, App>, link: &Rc<RefCell<Option<Link>>>, u: Update) {
    link.borrow().as_ref().unwrap().send(u);
    h.step();
    h.step();
}

/// Every text the window draws.
pub(super) fn drawn(h: &Harness<'_, App>) -> String {
    fn walk(s: &egui::Shape, out: &mut String) {
        match s {
            egui::Shape::Text(t) => {
                out.push_str(&t.galley.job.text);
                out.push('\n');
            }
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            _ => {}
        }
    }
    let mut out = String::new();
    for s in &h.output().shapes {
        walk(&s.shape, &mut out);
    }
    out
}

/// A lost server: the pill counts the seconds before the next try, stays named "offline" for a
/// screen reader, and the failure's message goes with the next answer (a refusal's stays).
#[test]
fn a_lost_server_says_when_it_is_asked_again() {
    let snap = || json!({"revision": 1, "model": {"tables": []}});
    let (mut h, link) = connected(snap());
    send(&mut h, &link, Update::Error("cannot reach the server".into()));
    send(&mut h, &link, Update::Offline { wait_ms: 8000 });
    let seconds = |h: &Harness<'_, App>| -> Option<u64> {
        let text = drawn(h);
        let line = text.lines().find(|l| l.starts_with("offline, retrying in "))?;
        line.split_whitespace().nth(3)?.parse().ok()
    };
    let first = seconds(&h).expect("the seconds before the next try");
    h.get_by_label("offline");
    for _ in 0..12 {
        h.step();
    }
    assert!(
        seconds(&h).expect("still counting") < first,
        "the seconds go down"
    );
    send(&mut h, &link, Update::Snapshot(loaded(snap())));
    h.get_by_label("live");
    assert_eq!(h.state().error, None, "the failure is over");
    send(&mut h, &link, Update::Interacted(Err("refused".into())));
    send(&mut h, &link, Update::Offline { wait_ms: 500 });
    send(&mut h, &link, Update::Snapshot(loaded(snap())));
    assert!(h.state().error.is_some(), "a refusal stays until it is read");
}

/// A server whose snapshots are of a later version than the window reads says so.
#[test]
fn a_newer_server_is_said() {
    let (mut h, link) = connected(json!({"version": 1, "revision": 1, "model": {"tables": []}}));
    assert!(h.query_by_label("Newer server").is_none());
    send(
        &mut h,
        &link,
        Update::Snapshot(loaded(
            json!({"version": 2, "revision": 1, "model": {"tables": []}}),
        )),
    );
    h.get_by_label("Newer server");
}

/// The last command's pill: its local time in the tooltip, and the error of a failed one, which
/// a screen reader hears with it.
#[test]
fn the_last_command_has_its_time_and_error() {
    let at = |ok: bool, ms: u64, error: Value| {
        json!({"revision": 1, "model": {"tables": []},
            "last_command": {"id": "measure.add", "ok": ok, "error": error, "at_ms": ms}})
    };
    // 1970-01-01T10:20:30Z, 12:20:30 where the window is
    let ms = (10 * 3600 + 20 * 60 + 30) * 1000;
    let (mut h, link) = connected(at(true, 1, Value::Null));
    send(
        &mut h,
        &link,
        Update::Snapshot(loaded(at(false, ms, json!("no table named Nope")))),
    );
    // the mark is drawn, the words are read
    let label = "Failed: New measure: no table named Nope";
    let pos = h.get_by_label(label).rect().center();
    h.hover_at(pos);
    for _ in 0..8 {
        h.step();
    }
    let text = drawn(&h);
    assert!(text.contains("12:20:30\nno table named Nope"), "{text}");
    assert!(text.contains("✕ Failed: New measure"), "{text}");
}

/// What another caller changed is lit on the page, the rest is not; a change of the view alone
/// and this window's own commands light nothing.
#[test]
fn a_change_by_another_caller_is_lit() {
    let snap = |rev: u64, title: &str, sel: u64| {
        let visual = |name: &str, title: &str, x: u64| {
            json!({"name": name, "type": "card", "title": title, "x": x, "y": 10, "width": 200,
                "height": 100, "data": {"selected": sel}})
        };
        json!({"revision": rev, "report": {"active_page": "p", "pages": [{"name": "p",
            "display_name": "P", "width": 1280, "height": 720,
            "visuals": [visual("a", title, 10), visual("b", "same", 300)]}]}})
    };
    let (mut h, link) = connected(snap(1, "one", 0));
    let lit = |h: &Harness<'_, App>| {
        ["a", "b"]
            .into_iter()
            .filter(|v| h.state().cmd.flash.visual_lit("p", v))
            .collect::<Vec<_>>()
    };
    send(&mut h, &link, Update::Snapshot(loaded(snap(1, "one", 1))));
    assert!(lit(&h).is_empty(), "a selection is not an edit");
    send(&mut h, &link, Update::Snapshot(loaded(snap(2, "two", 1))));
    assert_eq!(lit(&h), ["a"]);
    // it fades
    for _ in 0..40 {
        h.step();
    }
    assert!(lit(&h).is_empty(), "the light goes out");
    // this window's own edit
    h.state_mut().run(
        crate::actions::Call {
            id: "visual.add",
            params: json!({}),
        },
        crate::app::Then::Nothing,
    );
    send(&mut h, &link, Update::Snapshot(loaded(snap(3, "three", 1))));
    assert!(lit(&h).is_empty(), "the person's own edit is not lit");
    // and the next one is another caller's again
    send(&mut h, &link, Update::Snapshot(loaded(snap(4, "four", 1))));
    assert_eq!(lit(&h), ["a"]);
}

/// The page of `bicraft-cli view` (`set` changes its shell) on the reading report.
fn view_page(set: impl FnOnce(&mut Shell), size: (f32, f32)) -> Harness<'static, App> {
    let mut shell = engine_shell(Caps::BROWSER, super::reading_ui_tests::reading_session);
    shell.no_commands = true;
    set(&mut shell);
    let mut app = App::new("en-US", shell).with_sync_render();
    app.chrome = Chrome::Viewer;
    app.open_path(Path::new("reading.pbip"));
    let mut h = harness(app, size);
    wait(&mut h, "the page drawn", |h| {
        h.state().shown.is_some() && h.state().placed.is_some()
    });
    h
}

/// A document whose source names the file `file` to download (or why there is none).
fn served(download: Value) -> Value {
    json!({"revision": 1, "model": {"tables": []}, "source": {"path": "sales/a.pbix",
        "format": "pbix", "download": download}})
}

/// On a server the title row downloads the saved file, and says so when the session has changes
/// the file does not hold; without a file it is greyed with the reason.
#[test]
fn the_saved_file_is_downloaded_with_a_warning_on_unsaved_changes() {
    let got: Rc<RefCell<Vec<String>>> = Default::default();
    let open = |download: Value| {
        let mut shell = fixed(Caps::BROWSER, Some(loaded(served(download))));
        let to = Rc::clone(&got);
        shell.download = Some(Box::new(move |p: &str| to.borrow_mut().push(p.to_string())));
        let mut app = App::new("en-US", shell);
        app.open_path(Path::new("a.pbix"));
        let mut h = harness(app, (1280.0, 700.0));
        steps(&mut h, 4);
        h
    };
    let described = |h: &Harness<'_, App>| {
        h.get_by_role_and_label(Role::Button, "Download")
            .accesskit_node()
            .data()
            .description()
            .unwrap_or_default()
            .to_string()
    };
    let mut h = open(json!({"path": "sales/a.pbix", "unsaved": false, "reason": null}));
    assert!(!described(&h).contains("unsaved"), "{}", described(&h));
    h.get_by_role_and_label(Role::Button, "Download").click();
    steps(&mut h, 2);
    assert_eq!(*got.borrow(), ["sales/a.pbix"]);
    let mut h = open(json!({"path": "sales/a.pbix", "unsaved": true, "reason": null}));
    assert!(described(&h).contains("unsaved changes are not in it"));
    h.get_by_role_and_label(Role::Button, "Download").click();
    steps(&mut h, 2);
    assert_eq!(got.borrow().len(), 2);
    assert!(h.state().status.contains("without the unsaved changes"));
    let h = open(json!({"path": null, "unsaved": false,
        "reason": "model roles apply to you: the file holds every row"}));
    assert!(described(&h).contains("Model roles apply to you"));
    let button = h.get_by_role_and_label(Role::Button, "Download");
    assert!(button.accesskit_node().is_disabled());
}

/// `bicraft-cli view`'s page opens the saved file in Power BI Desktop: the shell is asked once
/// per click, and what the viewer answered is said.
#[test]
fn the_viewer_opens_the_saved_file_in_desktop() {
    let asked: Rc<RefCell<Vec<OpenSlot>>> = Default::default();
    let mut shell = fixed(
        Caps::BROWSER,
        Some(loaded(json!({"revision": 1, "model": {"tables": []}, "source":
            {"path": "a.pbix", "desktop": {"path": "C:\\x\\a.pbix", "reason": null, "unsaved": true}}}))),
    );
    let to = Rc::clone(&asked);
    shell.open_in_desktop = Some(Box::new(move |s| to.borrow_mut().push(s)));
    let mut app = App::new("en-US", shell);
    app.open_path(Path::new("a.pbix"));
    let mut h = harness(app, (1280.0, 700.0));
    steps(&mut h, 4);
    let label = "Open in Power BI Desktop";
    h.get_by_role_and_label(Role::Button, label).click();
    steps(&mut h, 2);
    assert_eq!(asked.borrow().len(), 1);
    // one at a time
    h.get_by_role_and_label(Role::Button, label).click();
    steps(&mut h, 2);
    assert_eq!(asked.borrow().len(), 1);
    *asked.borrow()[0].borrow_mut() = Some(Ok(("C:\\x\\a.pbix".into(), true)));
    steps(&mut h, 2);
    assert_eq!(h.state().status, "Opening a.pbix, without the unsaved changes");
    h.get_by_role_and_label(Role::Button, label).click();
    steps(&mut h, 2);
    *asked.borrow()[1].borrow_mut() = Some(Err("the open button is off".into()));
    steps(&mut h, 2);
    assert_eq!(h.state().error.as_deref(), Some("✕ the open button is off"));
}

/// The page of `bicraft-cli view`: the report and its model to read, no editing control, the last
/// command shown; the commands its server does not run are greyed with the reason, the exports
/// and reads it answers through the view are not.
#[test]
fn a_page_without_commands_reads_the_report_and_the_model() {
    let mut h = view_page(|_| {}, (1400.0, 860.0));
    assert!(h.query_by_label("Edit report").is_none());
    assert!(h.query_by_label("Home").is_none());
    for id in ["measure.add", "file.save", "model.validate"] {
        let why = crate::ribbon::state(h.state(), id).unwrap_err();
        assert!(why.contains("follows the file"), "{id}: {why}");
    }
    assert_eq!(crate::ribbon::state(h.state(), "visual.export_data"), Ok(()));
    h.get_by_role_and_label(Role::Button, "Model").click();
    steps(&mut h, 4);
    assert_eq!(h.state().tab, Tab::Model);
    assert_eq!(h.state().chrome, Chrome::Viewer);
    h.get_by_role_and_label(Role::Button, "Report").click();
    steps(&mut h, 4);
    assert_eq!(h.state().tab, Tab::Report);
    // the report alone, and back to the viewer (not to an editor this page has not)
    h.get_by_label("Report only").click();
    steps(&mut h, 4);
    h.get_by_label("Leave report only").click();
    steps(&mut h, 2);
    assert_eq!(h.state().chrome, Chrome::Viewer);
}

/// A viewer that takes no click (`--read-only`): the pages turn in the window alone, and Follow
/// active page goes back to the session's page and follows it.
#[test]
fn a_read_only_viewer_turns_its_own_pages_and_follows_again() {
    let snap = |active: &str| {
        let page = |n: &str| {
            json!({"name": n, "display_name": n.to_uppercase(), "width": 1280,
            "height": 720, "visuals": []})
        };
        json!({"revision": 1, "report": {"active_page": active,
            "pages": [page("a"), page("b"), page("c")]}})
    };
    let link: Rc<RefCell<Option<Link>>> = Default::default();
    let keep = link.clone();
    let first = snap("a");
    let mut shell = Shell::new(Caps::BROWSER, move |_origin, l| {
        l.send(Update::Snapshot(loaded(first.clone())));
        *keep.borrow_mut() = Some(l);
        Running::Driven(Box::new(Idle))
    });
    shell.no_commands = true;
    shell.view_only = true;
    let mut app = App::new("en-US", shell);
    app.chrome = Chrome::Viewer;
    app.open_path(Path::new("a.pbip"));
    let mut h = harness(app, (1200.0, 700.0));
    steps(&mut h, 3);
    let follow = "Follow active page";
    assert!(h.query_by_label(follow).is_none());
    // the session moves: followed
    send(&mut h, &link, Update::Snapshot(loaded(snap("b"))));
    assert_eq!(h.state().active_page(), 1);
    // the reader turns to C: theirs stays while the session moves
    h.get_by_label("C").click();
    steps(&mut h, 2);
    assert_eq!(h.state().active_page(), 2);
    send(&mut h, &link, Update::Snapshot(loaded(snap("a"))));
    assert_eq!(h.state().active_page(), 2, "the reader's own page");
    h.get_by_label(follow).click();
    steps(&mut h, 2);
    assert_eq!(h.state().active_page(), 0);
    assert!(h.query_by_label(follow).is_none());
    send(&mut h, &link, Update::Snapshot(loaded(snap("b"))));
    assert_eq!(h.state().active_page(), 1, "followed again");
}

/// Nothing on a read-only viewer's page looks or acts clickable: no hand over a slicer's item, no
/// item widget, and a click sends nothing and is no error.
#[test]
fn a_read_only_viewer_has_no_hit_areas() {
    let over_item = |view_only: bool| {
        let mut h = view_page(|s| s.view_only = view_only, (1400.0, 860.0));
        let at = {
            let img = h.state().shown.as_ref().unwrap().1.as_ref().unwrap().clone();
            let hit = img
                .hits
                .iter()
                .find(|x| x.check.as_ref().is_some_and(|c| c.label == "Toys"))
                .unwrap();
            let (x, y, w, hh) = hit.shape.bounds();
            let p = h.state().placed.unwrap();
            p.rect.min + egui::vec2(x + w / 2.0, y + hh / 2.0) * p.zoom
        };
        let answers = h.state().answers;
        h.hover_at(at);
        h.step();
        h.step();
        let hand = h.output().platform_output.cursor_icon == egui::CursorIcon::PointingHand;
        click(&mut h, at);
        steps(&mut h, 4);
        let item = h.query_by_label("Toys").is_some();
        let app = h.state();
        (hand, item, app.answers > answers, app.error.clone())
    };
    assert_eq!(over_item(false), (true, true, true, None), "a page that clicks");
    assert_eq!(over_item(true), (false, false, false, None));
}

/// A reader's panes in a small window go over the page, one at a time, closed until asked for;
/// Escape closes them, and the preferences keep nothing of it. The page keeps its width.
#[test]
fn a_small_windows_panes_go_over_the_page() {
    let mut h = view_page(|_| {}, (700.0, 900.0));
    steps(&mut h, 4);
    let before = h.state().prefs.panes;
    let page = h.state().placed.unwrap().rect;
    assert!(h.query_by_label("Open the Bookmarks pane").is_none(), "no rail");
    let title = "Collapse the Bookmarks pane";
    assert!(h.query_by_label(title).is_none());
    h.get_by_role_and_label(Role::Button, "Bookmarks").click();
    steps(&mut h, 4);
    let close = h.get_by_label(title).rect();
    assert!(close.max.x <= 700.0 && close.min.x > 0.0, "{close:?}");
    assert_eq!(h.state().placed.unwrap().rect, page, "the page keeps its place");
    // the other pane takes its place
    h.get_by_role_and_label(Role::Button, "Filters").click();
    steps(&mut h, 4);
    assert!(h.query_by_label(title).is_none());
    assert!(crate::panes::shown(h.state(), crate::panes::Pane::Filters));
    h.key_press(egui::Key::Escape);
    steps(&mut h, 4);
    assert!(!crate::panes::shown(h.state(), crate::panes::Pane::Filters));
    assert_eq!(h.state().prefs.panes, before);
}

/// A reload whose data is still to come lights the visual edited, not every visual whose values are
/// not there yet; and a command of this window that changed nothing does not hide the next change
/// of another caller.
#[test]
fn only_what_was_edited_is_lit_after_a_reload() {
    let snap = |rev: u64, title: &str, ready: bool| {
        let visual = |name: &str, title: &str| {
            let data = if ready {
                json!({"rows": [[1]]})
            } else {
                Value::Null
            };
            let state = if ready { "ok" } else { "not_evaluated" };
            let issues = if ready {
                json!([{"message": "too far"}])
            } else {
                json!([])
            };
            json!({"name": name, "type": "card", "title": title, "x": 10, "y": 10, "width": 200,
                "height": 100, "data": data, "data_state": {"state": state}, "issues": issues,
                "bound_pending": !ready})
        };
        json!({"revision": rev, "report": {"active_page": "p", "pages": [{"name": "p",
            "display_name": "P", "width": 1280, "height": 720,
            "visuals": [visual("a", title), visual("b", "same")]}]}})
    };
    let (mut h, link) = connected(snap(1, "one", true));
    let lit = |h: &Harness<'_, App>| {
        ["a", "b"]
            .into_iter()
            .filter(|v| h.state().cmd.flash.visual_lit("p", v))
            .collect::<Vec<_>>()
    };
    send(&mut h, &link, Update::Snapshot(loaded(snap(2, "two", false))));
    assert_eq!(lit(&h), ["a"]);
    for _ in 0..40 {
        h.step();
    }
    h.state_mut().run(
        crate::actions::Call {
            id: "report.refresh_visuals",
            params: json!({}),
        },
        crate::app::Then::Nothing,
    );
    // (a tag that waits for no answer is left alone)
    for tag in 1..=20 {
        let result = Err("refused".to_string());
        send(&mut h, &link, Update::Ran { tag, result });
    }
    send(&mut h, &link, Update::Snapshot(loaded(snap(3, "three", false))));
    assert_eq!(lit(&h), ["a"], "another caller's");
}

/// Escape belongs to the dialog over the page, then to the text being typed: the pane under them
/// stays.
#[test]
fn escape_closes_the_dialog_before_the_pane_under_it() {
    let mut h = view_page(|_| {}, (700.0, 900.0));
    steps(&mut h, 4);
    let shown = |h: &Harness<'_, App>| crate::panes::shown(h.state(), crate::panes::Pane::Filters);
    h.get_by_role_and_label(Role::Button, "Filters").click();
    steps(&mut h, 4);
    assert!(shown(&h));
    crate::options_dialog::open(h.state_mut(), crate::options_dialog::Page::GlobalDataLoad);
    steps(&mut h, 4);
    assert!(h.state().cmd.options.is_some() && h.state().keyboard.in_dialog());
    h.key_press(egui::Key::Escape);
    steps(&mut h, 4);
    assert!(h.state().cmd.options.is_none(), "the dialog closes");
    assert!(shown(&h), "the pane stays");
    let search = h
        .query_all_by(|n| matches!(n.role(), Role::SearchInput | Role::TextInput))
        .next()
        .map(|n| n.rect().center());
    if let Some(at) = search {
        h.hover_at(at);
        h.drag_at(at);
        h.drop_at(at);
        steps(&mut h, 2);
        h.key_press(egui::Key::Escape);
        steps(&mut h, 4);
        assert!(shown(&h), "typing in the pane");
    }
    h.key_press(egui::Key::Escape);
    steps(&mut h, 4);
    assert!(!shown(&h));
}
