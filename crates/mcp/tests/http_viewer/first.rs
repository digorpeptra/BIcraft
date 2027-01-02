//! The first page on a phone (`GET api/first`, docs/dev/browser-app.md, "The first page on a phone"): drawn for the
//! reader who asks, from what
//! their own roles let them see, and given to nobody else.

use super::embed::{ask_token, embed_config, embed_view};
use super::*;

const PHONE: &str = "w=390&h=738&d=2";

/// The answer's blocks: what is said of the picture, the two pictures, the snapshot.
fn first(a: SocketAddr, auth: &str, p: &Page, more: &str) -> (Value, Vec<u8>, Vec<u8>, Value) {
    let r = request(
        a,
        "GET",
        &format!("/w/a/view/api/first?v={}&{more}", p.vid),
        auth,
        b"",
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let mut body = r.body.as_slice();
    let mut next = || {
        let (n, rest) = body.split_first_chunk::<4>().unwrap();
        let (block, rest) = rest.split_at(u32::from_be_bytes(*n) as usize);
        body = rest;
        block.to_vec()
    };
    let (said, seen, under, state) = (next(), next(), next(), next());
    let (names, images) = (next(), next());
    assert!(body.is_empty());
    let json = |b: &[u8]| -> Value { serde_json::from_slice(b).unwrap() };
    let long: u64 = json(&names)
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n[1].as_u64().unwrap())
        .sum();
    assert_eq!(long, images.len() as u64);
    (json(&said), seen, under, json(&state))
}

/// Two readers of one report under different roles: each has the picture of their own figure and its words,
/// and neither can ask for the other's. The snapshot that comes with it is the one `api/state` gives.
#[test]
fn a_readers_first_page_holds_what_their_roles_let_them_see() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("viewer-first");
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    let card_name = roles_shop(a, &t.editor);
    let main = |snap: &Value| {
        let pages = snap["report"]["pages"].as_array().unwrap();
        pages
            .iter()
            .any(|p| p["name"] == snap["report"]["active_page"] && p["display_name"] == "Main")
    };
    let mut pictures = Vec::new();
    let mut views = Vec::new();
    for (who, own, others) in [
        (&t.reader, "150", ["12", "162"]),
        (&t.reader2, "12", ["150", "162"]),
    ] {
        let auth = bearer(who);
        let p = page(a, &auth);
        if !main(&state(a, &auth, &p)) {
            let r = interact(a, &auth, &p, &json!({"action": "page", "page": "Main"}));
            assert_eq!(r.status, 200, "{}", r.text());
        }
        let (said, seen, _, snap) = first(a, &auth, &p, PHONE);
        assert_eq!(said["page"], "Main");
        assert_eq!(said["roles"], 1, "the window says that roles are applied");
        assert!(seen.starts_with(b"\x89PNG"));
        let words = said["words"].to_string();
        assert!(words.contains(&format!("\"{own}\"")), "{words}");
        for other in others {
            assert!(!words.contains(&format!("\"{other}\"")), "{words}");
        }
        assert_eq!(
            card_value(&snap, &card_name),
            card_value(&state(a, &auth, &p), &card_name)
        );
        pictures.push(seen);
        views.push((auth, p));
    }
    assert_ne!(pictures[0], pictures[1]);
    let asked = |auth: &str, vid: &str| {
        let r = request(
            a,
            "GET",
            &format!("/w/a/view/api/first?v={vid}&{PHONE}"),
            auth,
            b"",
        );
        r.status
    };
    assert_eq!(asked(&views[0].0, &views[1].1.vid), 404, "another reader's view");
    assert_eq!(asked(&views[1].0, &views[0].1.vid), 404);
    assert_ne!(asked("", &views[0].1.vid), 200, "nobody");
}

/// What gets the snapshot alone: a window as wide as a computer's, an editor's, an address that names another
/// page. An editor who asks for the report alone is a reader of it.
#[test]
fn a_window_that_is_no_readers_phone_gets_the_snapshot_alone() {
    let t = tokens();
    let dir = workspace("viewer-first-none");
    let server = start(&dir, config(&t));
    let a = server.addr();
    shop(a, &t.editor);
    let (rd, ed) = (bearer(&t.reader), bearer(&t.editor));
    let (r, e) = (page(a, &rd), page(a, &ed));
    let go = json!({"action": "page", "page": "Main"});
    for (auth, p) in [(&rd, &r), (&ed, &e)] {
        assert_eq!(interact(a, auth, p, &go).status, 200);
    }
    let drawn = |auth: &str, p: &Page, more: &str| {
        let (said, seen, under, snap) = first(a, auth, p, more);
        assert!(snap["report"].is_object());
        assert!(!said.is_null() || (seen.is_empty() && under.is_empty()));
        !said.is_null()
    };
    assert!(drawn(&rd, &r, PHONE));
    assert!(drawn(&rd, &r, &format!("{PHONE}&page=main")));
    assert!(!drawn(&rd, &r, &format!("{PHONE}&page=Elsewhere")));
    assert!(!drawn(&rd, &r, "w=1280&h=720&d=1"));
    assert!(!drawn(&rd, &r, ""));
    assert!(!drawn(&ed, &e, PHONE));
    assert!(drawn(&ed, &e, &format!("{PHONE}&alone=1")));
    // on its side, the computer's page
    assert!(drawn(&rd, &r, "w=844&h=342&d=3&lying=1"));
    assert!(!drawn(&rd, &r, "w=844&h=342&d=3"));
}

/// An address that names a page, by either of its names: the picture is that page's, and so is the snapshot, so that
/// the app has nothing to turn. An editor's window, or a page that is not there, turns nothing.
#[test]
fn the_page_an_address_names_is_the_one_drawn() {
    let t = tokens();
    let dir = workspace("viewer-first-named");
    let server = start(&dir, config(&t));
    let a = server.addr();
    shop(a, &t.editor);
    run(a, &t.editor, "page.add", json!({"display_name": "Été 2026"}));
    run(
        a,
        &t.editor,
        "textbox.add",
        json!({"page": "Été 2026", "text": "Words of the summer"}),
    );
    run(a, &t.editor, "file.save", json!({}));
    let (rd, ed) = (bearer(&t.reader), bearer(&t.editor));
    let p = page(a, &rd);
    let snap = state(a, &rd, &p);
    let name = |shown: &str| {
        let pages = snap["report"]["pages"].as_array().unwrap();
        let page = pages.iter().find(|p| p["display_name"] == shown).unwrap();
        page["name"].as_str().unwrap().to_string()
    };
    let (summer, main) = (name("Été 2026"), name("Main"));
    for (named, want, shown) in [
        ("%C3%89t%C3%A9%202026", &summer, "Été 2026"),
        (main.as_str(), &main, "Main"),
        (summer.as_str(), &summer, "Été 2026"),
    ] {
        let (said, seen, _, snap) = first(a, &rd, &p, &format!("{PHONE}&page={named}"));
        assert_eq!(said["page"], shown);
        assert!(seen.starts_with(b"\x89PNG"));
        assert_eq!(snap["report"]["active_page"], want.as_str());
    }
    let (said, _, _, snap) = first(a, &rd, &p, &format!("{PHONE}&page=Elsewhere"));
    assert!(said.is_null());
    assert_eq!(
        snap["report"]["active_page"],
        summer.as_str(),
        "the page stays where it was"
    );
    let e = page(a, &ed);
    let before = state(a, &ed, &e)["report"]["active_page"].clone();
    let other = if before == main.as_str() { &summer } else { &main };
    let (said, _, _, snap) = first(a, &ed, &e, &format!("{PHONE}&page={other}"));
    assert!(said.is_null());
    assert_eq!(snap["report"]["active_page"], before);
}

/// An embedded report too, by its token alone.
#[test]
fn a_frames_first_page_is_its_tokens() {
    let t = tokens();
    let ow = tokens::generate().unwrap();
    let dir = workspace("viewer-first-embed");
    let server = start(&dir, embed_config(&t, &ow, true));
    let a = server.addr();
    roles_shop(a, &t.editor);
    let figure = |role: &str| {
        let r = ask_token(
            a,
            &bearer(&ow),
            &json!({"file": "roles.pbip", "model_roles": [role]}),
        );
        let token = r.json()["token"].as_str().unwrap().to_string();
        let auth = bearer(&token);
        let p = embed_view(a, &token);
        let go = json!({"action": "page", "page": "Main"});
        assert_eq!(interact(a, &auth, &p, &go).status, 200);
        let (said, ..) = first(a, &auth, &p, &format!("{PHONE}&alone=1"));
        (said["words"].to_string(), auth, p)
    };
    let (east, auth, _) = figure("East");
    let (west, _, other) = figure("West");
    assert!(east.contains("\"150\"") && !east.contains("\"12\""), "{east}");
    assert!(west.contains("\"12\"") && !west.contains("\"150\""), "{west}");
    let r = request(
        a,
        "GET",
        &format!("/w/a/view/api/first?v={}&{PHONE}", other.vid),
        &auth,
        b"",
    );
    assert_eq!(r.status, 404);
}
