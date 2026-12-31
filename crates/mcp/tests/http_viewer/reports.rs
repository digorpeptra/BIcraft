//! The reports a reader may open, listed for the home of a phone (docs/server/server-mode.md, "The reports of a
//! workspace"): no other is told of, neither by the list nor by its name; each with the date of its data and a
//! picture made under the reader's own roles; the page's view goes from one to another, each found as it was
//! left; a frame and an editor have no list.

use super::*;

fn visit(a: SocketAddr, auth: &str) -> Page {
    let j = session(a, auth).json();
    Page {
        vid: j["view"].as_str().unwrap().to_string(),
        token: j["token"].as_str().unwrap().to_string(),
    }
}

fn ask(a: SocketAddr, auth: &str, p: &Page, tail: &str) -> Response {
    let path = format!("/w/a/view/api/reports{tail}?v={}", p.vid);
    request(a, "GET", &path, auth, b"")
}

/// The whole list, once nothing more is to come.
fn list(a: SocketAddr, auth: &str, p: &Page) -> Vec<Value> {
    for _ in 0..100 {
        let r = ask(a, auth, p, "");
        assert_eq!(r.status, 200, "{}", r.text());
        let v = r.json();
        if v["more"] == false {
            return v["reports"].as_array().unwrap().clone();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the list never ended")
}

fn ids(all: &[Value]) -> Vec<&str> {
    all.iter().map(|r| r["id"].as_str().unwrap()).collect()
}

fn go(a: SocketAddr, auth: &str, p: &Page, id: &str) -> Response {
    interact(a, auth, p, &json!({"action": "open_report", "report": id}))
}

#[test]
fn a_reader_goes_from_one_report_to_another_and_finds_each_as_they_left_it() {
    let t = tokens();
    let dir = workspace("viewer-reports");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (slicer, card_name) = shop(a, &t.editor);
    run(
        a,
        &t.editor,
        "file.convert",
        json!({"from": "shop.pbip", "to": "north/shop copy.pbix"}),
    );
    let one = bearer(&t.reader);
    let p = visit(a, &one);
    let all = list(a, &one, &p);
    // (a model alone is no report, nor are the parts of a project)
    assert_eq!(ids(&all), ["north/shop copy.pbix", "shop.pbip"]);
    assert_eq!(
        (&all[0]["name"], &all[0]["folder"]),
        (&json!("shop copy"), &json!("north"))
    );
    assert!(
        all[0]["refreshed"].as_str().is_some_and(|d| d.ends_with('Z')),
        "{all:?}"
    );

    let toys = json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"});
    assert_eq!(interact(a, &one, &p, &toys).status, 200);
    let left = card(a, &one, &p, &card_name);
    assert_eq!(left, json!(5));
    let r = go(a, &one, &p, "north/shop copy.pbix");
    assert_eq!(r.status, 200, "{}", r.text());
    let snap = state(a, &one, &p);
    assert_eq!(snap["source"]["path"], "north/shop copy.pbix");
    assert_eq!(card(a, &one, &p, &card_name), json!(155));
    // the reader's own view alone went there
    let other = bearer(&t.reader2);
    assert_eq!(state(a, &other, &visit(a, &other))["source"]["path"], "shop.pbip");
    assert_eq!(go(a, &one, &p, "shop.pbip").status, 200);
    assert_eq!(state(a, &one, &p)["source"]["path"], "shop.pbip");
    assert_eq!(card(a, &one, &p, &card_name), left);

    // with the browser's login cookie too, and only from the page itself
    let cookie = login_cookie(a, &one);
    let html = request(a, "GET", "/w/a/view/?ui=html", &cookie, b"").text();
    let page = Page {
        vid: meta(&html, "bicraft-view-id"),
        token: meta(&html, "bicraft-interact-token"),
    };
    assert_eq!(list(a, &cookie, &page).len(), 2);
    assert_eq!(go(a, &cookie, &page, "north/shop copy.pbix").status, 200);
    let forged = Page {
        token: "0".repeat(32),
        ..page
    };
    assert_eq!(go(a, &cookie, &forged, "shop.pbip").status, 403);
    // another reader's view answers as one that is gone
    assert_eq!(ask(a, &other, &p, "").status, 404);
}

#[test]
fn a_reader_without_a_name_finds_each_report_as_they_left_it() {
    let t = tokens();
    let dir = workspace("viewer-reports-local");
    let (slicer, card_name) = {
        let server = start(&dir, config(&t));
        let found = shop(server.addr(), &t.editor);
        run(
            server.addr(),
            &t.editor,
            "file.convert",
            json!({"from": "shop.pbip", "to": "second.pbix"}),
        );
        found
    };
    let open = HttpConfig {
        read_only: true,
        ..HttpConfig::default()
    };
    let server = start(&dir, open);
    let a = server.addr();
    let p = visit(a, "");
    assert_eq!(go(a, "", &p, "shop.pbip").status, 200);
    let toys = json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"});
    assert_eq!(interact(a, "", &p, &toys).status, 200);
    assert_eq!(card(a, "", &p, &card_name), json!(5));
    assert_eq!(go(a, "", &p, "second.pbix").status, 200);
    assert_eq!(card(a, "", &p, &card_name), json!(155));
    assert_eq!(go(a, "", &p, "shop.pbip").status, 200);
    assert_eq!(card(a, "", &p, &card_name), json!(5));
}

#[test]
fn readers_of_different_roles_are_told_of_their_own_reports_only() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("viewer-reports-roles");
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    roles_shop(a, &t.editor);
    run(a, &t.editor, "page.set_active", json!({"page": "Main"}));
    run(a, &t.editor, "file.save", json!({}));
    // a report without East, one without West, one without any role
    for (gone, name) in [("East", "west only"), ("West", "nobody")] {
        run(a, &t.editor, "role.remove", json!({"name": gone}));
        run(
            a,
            &t.editor,
            "file.save_as",
            json!({"path": format!("{name}.pbip")}),
        );
    }
    let (east, west, ghost) = (bearer(&t.reader), bearer(&t.reader2), bearer(&rg));
    let (e, w, g) = (visit(a, &east), visit(a, &west), visit(a, &ghost));
    // before the list was asked for, and after
    let refused = |auth: &str, p: &Page, id: &str| {
        let r = go(a, auth, p, id);
        (r.status, r.text())
    };
    let missing = refused(&east, &e, "no such file.pbip");
    assert_eq!(missing.0, 404);
    assert_eq!(refused(&east, &e, "west only.pbip"), missing);
    let easts = list(a, &east, &e);
    let wests = list(a, &west, &w);
    assert_eq!(ids(&easts), ["roles.pbip"]);
    assert_eq!(ids(&wests), ["roles.pbip", "west only.pbip"]);
    assert_eq!(ids(&list(a, &ghost, &g)), Vec::<&str>::new());
    for id in [
        "west only.pbip",
        "nobody.pbip",
        "../a/roles.pbip",
        "model.bim",
        "",
    ] {
        assert_eq!(refused(&east, &e, id), missing, "{id}");
    }
    assert_eq!(refused(&ghost, &g, "roles.pbip"), missing);
    assert!(!ask(a, &east, &e, "").text().contains("west only"));

    // a picture of its own for each, which the other is not given
    let of = |all: &[Value]| all[0]["picture"].as_str().unwrap().to_string();
    let (pe, pw) = (of(&easts), of(&wests));
    let picture = |auth: &str, p: &Page, name: &str| ask(a, auth, p, &format!("/picture/{name}"));
    let (own, others) = (picture(&east, &e, &pe), picture(&west, &w, &pw));
    assert_eq!((own.status, others.status), (200, 200));
    assert_eq!(own.header("content-type").as_deref(), Some("image/png"));
    assert!(own.header("cache-control").unwrap().contains("private"));
    // (East's total is 150 and West's 12)
    assert!(own.body != others.body, "the same picture under two roles");
    assert_eq!(picture(&west, &w, &pe).status, 404);
    assert_eq!(picture(&east, &e, "x").status, 404);

    assert_eq!(go(a, &west, &w, "west only.pbip").status, 200);
    assert_eq!(state(a, &west, &w)["source"]["path"], "west only.pbip");
}

#[test]
fn an_editor_has_no_list_and_a_folder_without_a_report_an_empty_one() {
    let t = tokens();
    let dir = workspace("viewer-reports-none");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let ed = bearer(&t.editor);
    let p = visit(a, &ed);
    assert_eq!(ask(a, &ed, &p, "").status, 403);
    assert_eq!(go(a, &ed, &p, "shop.pbip").status, 404);
    let rd = bearer(&t.reader);
    let p = visit(a, &rd);
    assert_eq!(list(a, &rd, &p), Vec::<Value>::new());
}

#[test]
fn a_report_whose_file_is_damaged_leaves_the_view_where_it_is() {
    let t = tokens();
    let dir = workspace("viewer-reports-damaged");
    let server = start(&dir, config(&t));
    let a = server.addr();
    shop(a, &t.editor);
    std::fs::write(dir.path().join("a").join("damaged.pbix"), b"not a report").unwrap();
    let rd = bearer(&t.reader);
    let p = visit(a, &rd);
    assert_eq!(state(a, &rd, &p)["source"]["path"], "shop.pbip");
    // (a reader who may read the files is told of it, and why it does not open)
    assert_eq!(ids(&list(a, &rd, &p)), ["damaged.pbix", "shop.pbip"]);
    let r = go(a, &rd, &p, "damaged.pbix");
    assert_eq!(r.status, 404);
    assert!(r.text().contains("cannot be read"), "{}", r.text());
    assert_eq!(state(a, &rd, &p)["source"]["path"], "shop.pbip");
}

#[test]
fn a_frame_has_no_list_and_goes_to_no_other_report() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("viewer-reports-frame");
    let server = start(&dir, embed::embed_config(&t, &ow, true));
    let a = server.addr();
    shop(a, &t.editor);
    run(a, &t.editor, "file.save_as", json!({"path": "second.pbip"}));
    let r = embed::ask_token(a, &bearer(&ow), &json!({"file": "shop.pbip"}));
    let frame = bearer(r.json()["token"].as_str().unwrap());
    let p = embed::embed_view(a, frame.trim().rsplit(' ').next().unwrap());
    let r = ask(a, &frame, &p, "");
    assert_eq!(r.status, 403);
    assert!(!r.text().contains("second"), "{}", r.text());
    // one that is there is refused as one that is not
    let refused = |id: &str| {
        let r = go(a, &frame, &p, id);
        (r.status, r.text())
    };
    assert_eq!(refused("second.pbip").0, 404);
    assert_eq!(refused("second.pbip"), refused("nowhere.pbip"));
    assert_eq!(state(a, &frame, &p)["source"]["path"], "shop.pbip");
}
