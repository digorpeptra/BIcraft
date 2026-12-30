//! The owner's embed tokens screen (`crate::embed_tokens`, gap G162): offered to an owner only,
//! it lists the tokens, makes one under the roles chosen, shows it once with its HTML and copy
//! buttons, and revokes one. The server's side of each request is the source's.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps, wait};
use super::bookmarks_ui_tests::slicer_session;
use super::harness;
use crate::App;
use crate::shell::Caps;
use crate::source::{Driver, EmbedCall, Link, Loaded, Request, Running, Update};

/// A server as the window sees it: the snapshot of an owner (or of another role), and the
/// calls it was asked.
struct Server {
    link: Rc<RefCell<Option<Link>>>,
    asked: Rc<RefCell<Vec<EmbedCall>>>,
}

const TOKEN: &str = "bce_payload.signature";

impl Server {
    fn answer(&self, call: &EmbedCall) -> Value {
        match call {
            EmbedCall::List => json!({
                "tokens": [{"id": "abcdef1234567890", "file": "reports/sales.pbip",
                            "model_roles": ["East"], "expires_at": 1_000_600}],
                "complete": true, "now": 1_000_000, "framed_by": ["https://portal.example.com"],
                "page": "https://bi.example.com/w/a/view/embed/"}),
            EmbedCall::Issue(_) => json!({"token": TOKEN, "expires_at": 1_003_600,
                "expires_in": 3600, "id": "99", "page": "https://bi.example.com/w/a/view/embed/"}),
            EmbedCall::Revoke(id) => json!({"revoked": true, "id": id}),
        }
    }
}

/// A source that answers embed calls, over a snapshot whose `view.embed_tokens` is `offered`.
fn open(lang: &str, offered: bool) -> (Harness<'static, App>, Rc<RefCell<Vec<EmbedCall>>>) {
    let link: Rc<RefCell<Option<Link>>> = Default::default();
    let asked: Rc<RefCell<Vec<EmbedCall>>> = Default::default();
    let server = Rc::new(Server {
        link: Rc::clone(&link),
        asked: Rc::clone(&asked),
    });
    struct Source(Rc<Server>);
    impl Driver for Source {
        fn request(&self, r: Request) {
            if let Request::EmbedTokens { tag, call } = r {
                let result = Ok(self.0.answer(&call));
                self.0.asked.borrow_mut().push(call);
                if let Some(l) = self.0.link.borrow().as_ref() {
                    l.send(Update::Ran { tag, result });
                }
            }
        }
    }
    let mut shell = engine_shell(Caps::BROWSER, slicer_session);
    shell.start_source = Box::new(move |_, l| {
        *server.link.borrow_mut() = Some(l);
        Running::Driven(Box::new(Source(Rc::clone(&server))))
    });
    let mut app = App::new(lang, shell).with_sync_render();
    app.open_path(Path::new("sales.pbip"));
    let mut h = harness(app, (1600.0, 900.0));
    wait(&mut h, "the source started", |_| link.borrow().is_some());
    let mut snap = slicer_session().snapshot();
    snap["source"]["path"] = json!("reports/sales.pbip");
    snap["model"]["roles"] = json!(["East", "West"]);
    snap["view"] = json!({"role": "editor", "embed_tokens": offered});
    let send = |u| link.borrow().as_ref().unwrap().send(u);
    send(Update::Connected {
        access: if offered { "owner" } else { "editor" }.into(),
    });
    send(Update::Snapshot(Loaded {
        snap: std::sync::Arc::new(snap),
        assets: Default::default(),
        seq: 1,
    }));
    wait(&mut h, "the page drawn", |h| h.state().shown.is_some());
    (h, asked)
}

#[test]
fn only_an_owner_is_offered_the_screen() {
    let (h, _) = open("en-US", false);
    assert!(h.query_by_label("Embed").is_none());
    assert!(h.state().cmd.embed.is_none());
    let (mut h, asked) = open("en-US", false);
    // not even by asking for it
    crate::embed_tokens::open(h.state_mut());
    steps(&mut h, 3);
    assert!(h.state().cmd.embed.is_none() && asked.borrow().is_empty());
    let (h, _) = open("en-US", true);
    h.get_by_label("Embed");
}

#[test]
fn an_owner_makes_copies_and_revokes_tokens() {
    let (mut h, asked) = open("en-US", true);
    h.get_by_label("Embed").click();
    wait(&mut h, "the list", |h| {
        h.state().cmd.embed.as_ref().is_some_and(|d| d.listed)
    });
    assert_eq!(asked.borrow().as_slice(), [EmbedCall::List]);
    // the listed token, without any secret, and its Revoke button names it
    h.get_by_label_contains("expires in 10 min");
    h.get_by_label("Revoke abcdef12");
    // make one under a role
    h.get_by_label("East").click();
    steps(&mut h, 3);
    h.get_by_label("Make a token").click();
    wait(&mut h, "the token shown", |h| {
        h.state().cmd.embed.as_ref().is_some_and(|d| d.made.is_some())
    });
    assert_eq!(
        asked.borrow()[1],
        EmbedCall::Issue(json!({"file": "reports/sales.pbip", "ttl_secs": 3600, "model_roles": ["East"]}))
    );
    steps(&mut h, 3);
    let made = h.state().cmd.embed.as_ref().unwrap().made.clone().unwrap();
    assert_eq!(made.token, TOKEN);
    // never in a debug print of the window's state
    assert!(!format!("{:?}", h.state().cmd).contains(TOKEN));
    assert!(
        made.snippet
            .contains("<iframe src=\"https://bi.example.com/w/a/view/embed/#token=bce_")
    );
    // the copy buttons put exactly that on the clipboard
    for (button, wanted) in [("Copy token", &made.token), ("Copy HTML", &made.snippet)] {
        h.get_by_label(button).scroll_to_me();
        steps(&mut h, 3);
        h.get_by_label(button).click();
        h.step();
        let copied = h.output().platform_output.commands.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        });
        assert_eq!(copied.as_deref(), Some(wanted.as_str()), "{button}");
        steps(&mut h, 2);
    }
    // revoke the listed one
    h.get_by_label("Revoke abcdef12").scroll_to_me();
    steps(&mut h, 3);
    h.get_by_label("Revoke abcdef12").click();
    steps(&mut h, 4);
    assert!(
        asked
            .borrow()
            .contains(&EmbedCall::Revoke("abcdef1234567890".into()))
    );
    // closing forgets the token
    h.get_by_label("Close").scroll_to_me();
    steps(&mut h, 3);
    h.get_by_label("Close").click();
    steps(&mut h, 3);
    assert!(h.state().cmd.embed.is_none());
}

#[test]
fn the_screen_speaks_french() {
    let (mut h, _) = open("fr-FR", true);
    h.get_by_label("Intégrer").click();
    wait(&mut h, "the list", |h| {
        h.state().cmd.embed.as_ref().is_some_and(|d| d.listed)
    });
    steps(&mut h, 3);
    h.get_by_label("Créer un jeton");
    h.get_by_label("Révoquer abcdef12");
    h.get_by_label_contains("expire dans 10 min");
}

/// A frame on a server: the snapshot's `view.embed_export` as its token says, in the report-only
/// view; the actions it asked the source to export.
fn frame(pdf: bool, data: bool) -> (Harness<'static, App>, Rc<RefCell<Vec<Value>>>) {
    frame_answered(pdf, data, |_| {
        Err("this embed token does not allow this export".into())
    })
}

/// [`frame`], its server answering an export with `answer`.
fn frame_answered(
    pdf: bool,
    data: bool,
    answer: fn(&Value) -> Result<Value, String>,
) -> (Harness<'static, App>, Rc<RefCell<Vec<Value>>>) {
    let link: Rc<RefCell<Option<Link>>> = Default::default();
    let asked: Rc<RefCell<Vec<Value>>> = Default::default();
    type Answer = fn(&Value) -> Result<Value, String>;
    struct Source(Rc<RefCell<Option<Link>>>, Rc<RefCell<Vec<Value>>>, Answer);
    impl Driver for Source {
        fn request(&self, r: Request) {
            if let Request::Export { tag, action } = r {
                let result = (self.2)(&action);
                self.1.borrow_mut().push(action);
                if let Some(l) = self.0.borrow().as_ref() {
                    l.send(Update::Ran { tag, result });
                }
            }
        }
    }
    let mut shell = engine_shell(Caps::BROWSER, slicer_session);
    let (kept, log) = (Rc::clone(&link), Rc::clone(&asked));
    shell.start_source = Box::new(move |_, l| {
        *kept.borrow_mut() = Some(l);
        Running::Driven(Box::new(Source(Rc::clone(&kept), Rc::clone(&log), answer)))
    });
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(Path::new("sales.pbip"));
    let mut h = harness(app, (900.0, 600.0));
    wait(&mut h, "the source started", |_| link.borrow().is_some());
    let mut snap = slicer_session().snapshot();
    snap["view"] = json!({"role": "reader", "embed_export": {"pdf": pdf, "data": data}});
    let send = |u| link.borrow().as_ref().unwrap().send(u);
    send(Update::Connected {
        access: "reader".into(),
    });
    send(Update::Snapshot(Loaded {
        snap: std::sync::Arc::new(snap),
        assets: Default::default(),
        seq: 1,
    }));
    wait(&mut h, "the page drawn", |h| h.state().shown.is_some());
    h.state_mut().chrome = crate::reading::Chrome::Report {
        tabs: true,
        fixed: true,
    };
    steps(&mut h, 3);
    (h, asked)
}

/// A frame shows Export to PDF and Print only when its token allows them, and offers a visual's
/// data only when it allows that; a refusal of the server is shown.
#[test]
fn a_frame_offers_only_the_exports_its_token_allows() {
    let (h, _) = frame(false, false);
    assert!(h.query_by_label("Export to PDF").is_none() && h.query_by_label("Print").is_none());
    for id in ["visual.export_data", "report.export_pdf", "report.print"] {
        let why = crate::ribbon::state(h.state(), id).unwrap_err();
        assert!(why.contains("frame does not allow"), "{id}: {why}");
    }
    let (mut h, asked) = frame(true, true);
    for id in ["visual.export_data", "report.export_pdf"] {
        let why = crate::ribbon::state(h.state(), id).err().unwrap_or_default();
        assert!(!why.contains("frame does not allow"), "{id}: {why}");
    }
    for (button, action) in [("Export to PDF", "export_pdf"), ("Print", "print")] {
        h.get_by_label(button).click();
        steps(&mut h, 4);
        let last = asked.borrow().last().cloned().unwrap_or_default();
        assert_eq!(
            (last["action"].as_str(), last["pages"].as_str()),
            (Some(action), Some("current")),
            "{last}"
        );
        // a `page` would name one, and none is called "current"
        assert!(last["page"].is_null(), "{last}");
    }
    let shown = h.state().error.clone().unwrap_or_default();
    assert!(shown.contains("does not allow this export"), "{shown}");
}

/// A frame's reader picks the pages of Export to PDF and Print: the page shown, all of those the
/// tabs show, or a range of them; a range that is not one exports nothing.
#[test]
fn a_frames_reader_picks_the_pages_to_export() {
    let (mut h, asked) = frame(true, false);
    let names: Vec<String> = crate::page_tabs::tab_pages(&h.state().loaded.as_ref().unwrap().snap)
        .into_iter()
        .filter(|p| !p.hidden)
        .map(|p| p.name)
        .collect();
    assert!(names.len() > 1, "{names:?}");
    let choose = |h: &mut Harness<'static, App>, which: &str| {
        h.get_by_label_contains("Pages: ").click();
        steps(h, 4);
        h.get_by_label(which).click();
        steps(h, 2);
        h.key_press(egui::Key::Escape);
        steps(h, 4);
    };
    choose(&mut h, "All pages");
    for (button, action) in [("Export to PDF", "export_pdf"), ("Print", "print")] {
        h.get_by_label(button).click();
        steps(&mut h, 4);
        let last = asked.borrow().last().cloned().unwrap();
        assert_eq!((&last["action"], &last["pages"]), (&json!(action), &json!(names)));
    }
    // the range typed, in the menu
    for (typed, pages) in [("2", Some(json!([names[1]]))), ("9-", None)] {
        h.get_by_label_contains("Pages: ").click();
        steps(&mut h, 4);
        h.state_mut().cmd.frame_pages = Default::default();
        steps(&mut h, 2);
        let field = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Pages to export");
        field.focus();
        steps(&mut h, 2);
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Pages to export")
            .type_text(typed);
        steps(&mut h, 3);
        h.key_press(egui::Key::Escape);
        steps(&mut h, 4);
        let before = asked.borrow().len();
        h.get_by_label("Export to PDF").click();
        steps(&mut h, 4);
        match pages {
            Some(p) => assert_eq!(asked.borrow().last().unwrap()["pages"], p),
            None => assert_eq!(asked.borrow().len(), before),
        }
    }
}

/// A frame says what became of an export, on the screen and to a screen reader: the file saved, or
/// the print dialog; until the next export or another page (G502).
#[test]
fn a_frame_says_what_its_export_saved() {
    let (mut h, _) = frame_answered(true, false, |action| {
        let mut v = json!({"download": "api/download/0", "name": "sales.pdf"});
        // a browser that cannot print saves the file, and the answer has no `printed`
        if action["action"] == "print" && action["pages"] == "current" {
            v["printed"] = json!(true);
        }
        Ok(v)
    });
    // as the browser takes them: when they change
    let (mut words, mut last) = (crate::outline::Follower::default(), String::new());
    let mut said = |h: &Harness<'static, App>| {
        if let Some(o) = words.changed(h.state()) {
            last = o.message;
        }
        last.clone()
    };
    assert_eq!(said(&h), "");
    for (button, words) in [
        ("Export to PDF", "Downloaded: sales.pdf"),
        ("Print", "print dialog: sales.pdf"),
        ("Export to PDF", "Downloaded: sales.pdf"),
    ] {
        h.get_by_label(button).click();
        steps(&mut h, 4);
        assert!(
            h.query_all_by_label_contains(words).count() > 0,
            "{button}: {words}"
        );
        let heard = said(&h);
        assert!(heard.contains(words), "{button}: {heard:?}");
    }
    let other = crate::page_tabs::tab_pages(&h.state().loaded.as_ref().unwrap().snap)[1]
        .name
        .clone();
    h.state_mut().interact(json!({"action": "page", "page": other}));
    let mut snap = (*h.state().loaded.as_ref().unwrap().snap).clone();
    snap["report"]["active_page"] = json!(other);
    h.state_mut().loaded.as_mut().unwrap().snap = std::sync::Arc::new(snap);
    steps(&mut h, 4);
    assert_eq!(said(&h), "", "the page shown is said, not the file of another");
    assert!(h.query_by_label_contains("Downloaded").is_none());
}
