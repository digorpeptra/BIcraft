//! The status bar's Stop (stop_ui.rs): it comes with a command that lasts, stops that one, says that it
//! stops, then that nothing was changed; in English and French.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::backstage_tests::{engine_shell, steps, wait};
use super::harness;
use super::model_sec_ui_tests::{click, session};
use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::shell::{Caps, Shell};
use crate::source::{Driver, Request, Running, Update};

type Say = Box<dyn Fn(Update)>;

/// The document's source, whose refresh and save last until they are told to stop, or for ever.
struct Holds {
    inner: Box<dyn Driver>,
    say: Say,
    held: Rc<RefCell<Vec<u64>>>,
}

impl Driver for Holds {
    fn request(&self, r: Request) {
        match r {
            Request::Command { tag, id, .. } if id == "model.refresh" || id == "file.save" => {
                (self.say)(Update::Loading("Sales".into()));
                self.held.borrow_mut().push(tag);
            }
            r => self.inner.request(r),
        }
    }

    fn cancel(&self, tag: u64) {
        self.held.borrow_mut().retain(|t| *t != tag);
        // (what it was saying when it heard)
        (self.say)(Update::Writing(None));
    }
}

#[test]
fn a_long_command_is_stopped_from_the_status_bar() {
    for (lang, stop, stopping, stopped) in [
        ("en-US", "Stop", "Stopping…", "Stopped. Nothing was changed."),
        (
            "fr-FR",
            "Arrêter",
            "Arrêt en cours…",
            "Arrêté. Rien n'a été modifié.",
        ),
    ] {
        let held: Rc<RefCell<Vec<u64>>> = Rc::default();
        let say: Rc<RefCell<Option<Say>>> = Rc::default();
        let (h2, s2) = (Rc::clone(&held), Rc::clone(&say));
        let engine = engine_shell(Caps::DESKTOP, session);
        let shell = Shell::new(Caps::DESKTOP, move |o, link| {
            let (own, out) = (link.updates(), link.updates());
            *s2.borrow_mut() = Some(Box::new(out));
            match (engine.start_source)(o, link) {
                Running::Driven(inner) => Running::Driven(Box::new(Holds {
                    inner,
                    say: Box::new(own),
                    held: Rc::clone(&h2),
                })),
                r => r,
            }
        });
        let mut app = App::new(lang, shell).with_sync_render();
        app.open_path(Path::new("shop.pbip"));
        let mut h = harness(app, (1280.0, 860.0));
        wait(&mut h, "the page", |h| h.state().shown.is_some());
        let run = |h: &mut egui_kittest::Harness<'_, App>, id: &'static str| {
            assert!(h.state_mut().run(
                Call {
                    id,
                    params: json!({}),
                },
                Then::Nothing
            ));
            h.state().last_tag()
        };
        assert!(h.query_by_label(stop).is_none());
        let first = run(&mut h, "model.refresh");
        let second = run(&mut h, "file.save");
        wait(&mut h, "Stop", |h| h.query_by_label(stop).is_some());
        assert!(h.state().status.contains("Sales"), "{}", h.state().status);
        click(&mut h, stop);
        // the one that runs, not the one behind it
        assert_eq!(*held.borrow(), [second]);
        assert_eq!(h.state().status, stopping);
        assert!(h.query_by_label(stop).is_none(), "asked twice");
        let answer = |tag: u64, e: &str| {
            let result = Err(e.to_string());
            (say.borrow().as_ref().unwrap())(Update::Ran { tag, result });
        };
        answer(
            first,
            "`model.refresh` was stopped: cancelled by the client; nothing it was making was kept",
        );
        steps(&mut h, 2);
        assert_eq!(h.state().status, stopped);
        assert_eq!(h.state().error, None, "what the user asked for is no failure");
        // the next one has its own button, and a failure of its own is shown
        wait(&mut h, "Stop again", |h| h.query_by_label(stop).is_some());
        answer(second, "the disk is full");
        steps(&mut h, 2);
        assert!(h.state().error.is_some());
        assert!(h.query_by_label(stop).is_none());
    }
}
