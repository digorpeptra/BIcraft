//! The browser page's Sign out (docs/server/auth.md, "Signing out") through the accessibility tree
//! (egui_kittest, no GPU): offered beside the role only when the shell can sign out; a click asks
//! the shell once and its answer becomes the status.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::backstage_tests::{engine_shell, report_session, steps};
use super::harness;
use crate::App;
use crate::shell::{Caps, SignOutSlot};

/// The shell's answer to a sign-out.
type Answer = Result<u64, String>;

/// A window on a one-page report as a reader; with `calls`, the shell signs out (counting the
/// calls there) and answers `answer`.
fn reader(calls: Option<Rc<Cell<u32>>>, answer: Answer) -> Harness<'static, App> {
    let mut shell = engine_shell(Caps::DESKTOP, || report_session(1));
    if let Some(calls) = calls {
        shell.sign_out = Some(Box::new(move |slot: SignOutSlot| {
            calls.set(calls.get() + 1);
            *slot.borrow_mut() = Some(answer.clone());
        }));
    }
    let mut app = App::new("en-US", shell);
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1280.0, 800.0));
    steps(&mut h, 6);
    // as a server's source says (`Update::Connected`)
    h.state_mut().access = Some("reader".into());
    steps(&mut h, 2);
    h
}

#[test]
fn sign_out_asks_the_shell_and_says_what_happened() {
    // no sign-out in the shell (the desktop): no button
    let h = reader(None, Ok(0));
    assert!(h.query_by_role_and_label(Role::Button, "Sign out").is_none());
    // a login of the server's own: ended
    let calls = Rc::new(Cell::new(0));
    let mut h = reader(Some(Rc::clone(&calls)), Ok(1));
    h.get_by_role_and_label(Role::Button, "Sign out").click();
    steps(&mut h, 3);
    assert_eq!(calls.get(), 1);
    assert_eq!(h.state().status, "Signed out.");
    // a sign-in the server did not give (a proxy's): sign out there
    let mut h = reader(Some(Rc::clone(&calls)), Ok(0));
    h.get_by_role_and_label(Role::Button, "Sign out").click();
    steps(&mut h, 3);
    assert_eq!(calls.get(), 2);
    assert!(
        h.state().status.contains("did not sign you in"),
        "{}",
        h.state().status
    );
    // a refusal is said
    let mut h = reader(Some(calls), Err("refused by the server (403)".into()));
    h.get_by_role_and_label(Role::Button, "Sign out").click();
    steps(&mut h, 3);
    assert!(h.state().status.contains("refused"), "{}", h.state().status);
}
