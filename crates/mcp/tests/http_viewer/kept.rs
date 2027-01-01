//! What a reader left in a report is there on their next visit (docs/dev/auth.md, "What a reader finds
//! again"): per reader, per report and per set of model roles, never for a frame or on a server
//! without authentication, across a restart only with `--viewer-logins-dir`, and gone once the
//! reader goes back to the report's own state.

use super::*;

/// A new view of the browser app for `auth`, as its page asks for one.
fn visit(a: SocketAddr, auth: &str) -> Page {
    let j = session(a, auth).json();
    Page {
        vid: j["view"].as_str().unwrap().to_string(),
        token: j["token"].as_str().unwrap().to_string(),
    }
}

fn pick_toys(a: SocketAddr, auth: &str, p: &Page, slicer: &str) {
    let r = interact(
        a,
        auth,
        p,
        &json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(r.status, 200, "{}", r.text());
}

#[test]
fn a_reader_finds_the_report_as_they_left_it_and_nobody_else_does() {
    let t = tokens();
    let dir = workspace("viewer-kept-visits");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (slicer, card_name) = shop(a, &t.editor);
    let (one, two, ed) = (bearer(&t.reader), bearer(&t.reader2), bearer(&t.editor));
    let first = visit(a, &one);
    let all = card(a, &one, &first, &card_name);
    assert_eq!(
        state(a, &one, &first)["view"]["kept"],
        json!({"changed": false, "restored": false})
    );
    pick_toys(a, &one, &first, &slicer);
    let toys = card(a, &one, &first, &card_name);
    assert_ne!(toys, all);
    assert_eq!(state(a, &one, &first)["view"]["kept"]["restored"], false);

    // the same reader's next visit, and the snapshot kept for it, say where it comes from
    let next = visit(a, &one);
    assert_eq!(card(a, &one, &next, &card_name), toys);
    for _ in 0..2 {
        let kept = state(a, &one, &next)["view"]["kept"].clone();
        assert_eq!(kept, json!({"changed": true, "restored": true}));
    }
    // another reader, an editor and the HTML page, which has no way back, see the report as saved
    assert_eq!(card(a, &two, &visit(a, &two), &card_name), all);
    let editors = visit(a, &ed);
    assert_eq!(card(a, &ed, &editors, &card_name), all);
    assert_eq!(state(a, &ed, &editors)["view"]["kept"], Value::Null);
    assert_eq!(card(a, &one, &page(a, &one), &card_name), all);

    // back to the report's own state: this visit and the next ones
    let r = interact(a, &one, &next, &json!({"action": "reset"}));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(card(a, &one, &next, &card_name), all);
    assert_eq!(
        state(a, &one, &next)["view"]["kept"],
        json!({"changed": false, "restored": false})
    );
    assert_eq!(card(a, &one, &visit(a, &one), &card_name), all);
}

#[test]
fn an_action_sent_before_the_first_snapshot_adds_to_what_was_left() {
    let t = tokens();
    let dir = workspace("viewer-kept-first-action");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (slicer, card_name) = shop(a, &t.editor);
    let one = bearer(&t.reader);
    let first = visit(a, &one);
    pick_toys(a, &one, &first, &slicer);
    let toys = card(a, &one, &first, &card_name);
    let next = visit(a, &one);
    let r = interact(
        a,
        &one,
        &next,
        &json!({"action": "clear_selection", "page": "Main"}),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(card(a, &one, &next, &card_name), toys);
    assert_eq!(card(a, &one, &visit(a, &one), &card_name), toys);
}

#[test]
fn kept_views_outlive_a_restart_only_in_the_operators_folder() {
    let t = tokens();
    let dir = workspace("viewer-kept-restart");
    let keep = TempDir::new("viewer-kept-restart-folder");
    let with = |dir: bool| HttpConfig {
        logins_dir: dir.then(|| keep.path().to_path_buf()),
        ..config(&t)
    };
    let one = bearer(&t.reader);
    let mut server = start(&dir, with(true));
    let (slicer, card_name) = shop(server.addr(), &t.editor);
    let p = visit(server.addr(), &one);
    let all = card(server.addr(), &one, &p, &card_name);
    pick_toys(server.addr(), &one, &p, &slicer);
    let toys = card(server.addr(), &one, &p, &card_name);
    let folder = keep.path().join("viewer-kept");
    let files = || std::fs::read_dir(&folder).map_or(0, |d| d.count());

    let reopen = |server: HttpServer, with: HttpConfig| {
        drop(server);
        let server = start(&dir, with);
        run(
            server.addr(),
            &t.editor,
            "file.open",
            json!({"path": "shop.pbip"}),
        );
        server
    };
    server = reopen(server, with(true));
    assert_eq!(files(), 1);
    // the file says neither who nor what
    let file = std::fs::read_dir(&folder)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains("shop.pbip") && !text.contains("\"re\""), "{text}");
    let p = visit(server.addr(), &one);
    assert_eq!(card(server.addr(), &one, &p, &card_name), toys);

    // without the folder a restart forgets
    server = reopen(server, with(false));
    let p = visit(server.addr(), &one);
    assert_eq!(card(server.addr(), &one, &p, &card_name), all);

    // a reset removes the file, and a broken one is no state
    server = reopen(server, with(true));
    let p = visit(server.addr(), &one);
    interact(server.addr(), &one, &p, &json!({"action": "reset"}));
    drop(server);
    assert_eq!(files(), 0);
    std::fs::write(&file, "{\"version\":1").unwrap();
    server = start(&dir, with(true));
    run(
        server.addr(),
        &t.editor,
        "file.open",
        json!({"path": "shop.pbip"}),
    );
    let p = visit(server.addr(), &one);
    assert_eq!(card(server.addr(), &one, &p, &card_name), all);
}

#[test]
fn callers_without_an_identity_of_their_own_keep_nothing() {
    let dir = workspace("viewer-kept-nobody");
    let server = start(&dir, HttpConfig::default());
    let a = server.addr();
    let p = visit(a, "");
    assert_eq!(state(a, "", &p)["view"]["kept"], Value::Null);
}

#[test]
fn a_report_whose_author_forbids_it_keeps_no_filters() {
    let t = tokens();
    let dir = workspace("viewer-kept-forbidden");
    let keep = TempDir::new("viewer-kept-forbidden-folder");
    let server = start(
        &dir,
        HttpConfig {
            logins_dir: Some(keep.path().to_path_buf()),
            ..config(&t)
        },
    );
    let a = server.addr();
    let (slicer, card_name) = shop(a, &t.editor);
    let one = bearer(&t.reader);
    let first = visit(a, &one);
    let all = card(a, &one, &first, &card_name);
    pick_toys(a, &one, &first, &slicer);
    let toys = card(a, &one, &first, &card_name);
    assert_eq!(card(a, &one, &visit(a, &one), &card_name), toys);

    let set = |on: bool| {
        run(a, &t.editor, "report.settings", json!({"persistent_filters": on}));
        run(a, &t.editor, "file.save", json!({}));
    };
    set(false);
    // what was left before is not shown, nor what is chosen from now on
    let next = visit(a, &one);
    assert_eq!(card(a, &one, &next, &card_name), all);
    pick_toys(a, &one, &next, &slicer);
    assert_eq!(card(a, &one, &next, &card_name), toys);
    assert_eq!(card(a, &one, &visit(a, &one), &card_name), all);
    // and it is gone, for a report that keeps them again and from the disk
    set(true);
    assert_eq!(card(a, &one, &visit(a, &one), &card_name), all);
    drop(server);
    let left = std::fs::read_dir(keep.path().join("viewer-kept")).map_or(0, |d| d.count());
    assert_eq!(left, 0);
}

/// The report a workspace had open is there for its readers after a restart, before any editor comes, and its unsaved edits stay
/// their editor's; without a folder of the operator's nothing is remembered.
#[test]
fn readers_find_the_last_report_after_a_restart() {
    let t = tokens();
    for folder in ["logins", "recovery"] {
        let dir = workspace("viewer-last-open");
        let keep = TempDir::new("viewer-last-open-folder");
        let with = || HttpConfig {
            logins_dir: (folder == "logins").then(|| keep.path().to_path_buf()),
            recovery_dir: (folder == "recovery").then(|| keep.path().to_path_buf()),
            ..config(&t)
        };
        let server = start(&dir, with());
        shop(server.addr(), &t.editor);
        run(
            server.addr(),
            &t.editor,
            "measure.set",
            json!({"name": "Total", "expression": "0"}),
        );
        drop(server);
        let server = start(&dir, with());
        assert_eq!(measure(server.addr(), &t.reader, "Total"), 155.0, "{folder}");
        let one = bearer(&t.reader);
        let snap = state(server.addr(), &one, &page(server.addr(), &one));
        assert_eq!(snap["source"]["path"], "shop.pbip", "{folder}");
        drop(server);
        // a file that is gone, or that says another place, opens nothing
        let inner = match folder {
            "logins" => "workspace-open",
            _ => ".workspace-open",
        };
        let file = keep.path().join(inner).join("a.json");
        assert!(file.is_file(), "{folder}");
        for wrong in ["{\"path\": \"../b/x.pbip\"}", "{\"path\": \"gone.pbip\"}", "{"] {
            std::fs::write(&file, wrong).unwrap();
            let server = start(&dir, with());
            let snap = state(server.addr(), &one, &page(server.addr(), &one));
            assert!(snap["source"]["path"].is_null(), "{wrong}: {}", snap["source"]);
        }
    }
    let dir = workspace("viewer-last-open-none");
    let server = start(&dir, config(&t));
    shop(server.addr(), &t.editor);
    drop(server);
    let server = start(&dir, config(&t));
    let one = bearer(&t.reader);
    let snap = state(server.addr(), &one, &page(server.addr(), &one));
    assert!(snap["source"]["path"].is_null());
}
