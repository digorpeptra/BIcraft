//! Home › Data source settings › Sign in… and Sign out (docs/dev/sign-in.md) through the
//! accessibility tree (egui_kittest, no GPU) on an engine session, against the local OAuth 2.0
//! provider of `bicraft-auth` (loopback only): Sign in runs `source.sign_in`, the page it names is
//! opened, the list follows the sign-in until the account shows, Sign out runs
//! `source.sign_out`. Sign-ins are remembered in a memory store, never the user's.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use bicraft_auth::fake_provider::{self, ACCOUNT, CLIENT_ID};
use bicraft_auth::signin_store::MemoryStore;
use bicraft_engine::Session;
use bicraft_engine::signin::SignIns;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::backstage_tests::{engine_shell, steps};
use super::get_data_ui_tests::{click, last_sent, type_into};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

const SERVER: &str = "db.example";

/// A model, a SQL Server login and a privacy level (so the source is listed) for `SERVER`, and a
/// memory store.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("report.new", json!({})),
        (
            "source.credentials",
            json!({"server": SERVER, "user": "reader", "password": "pw"}),
        ),
        (
            "source.privacy",
            json!({"kind": "sqlserver", "source": SERVER, "level": "organizational"}),
        ),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.sign_ins = SignIns::with_store(Arc::new(MemoryStore::default()));
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() && h.state().loaded.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h.state_mut().ribbon_tab = RTab::Home;
    steps(&mut h, 3);
    h
}

fn sign_in_state(a: &App) -> Option<String> {
    a.cmd
        .source_settings
        .as_ref()
        .and_then(|d| d.rows.as_ref())
        .and_then(|rows| rows.iter().find(|r| r.source == SERVER))
        .and_then(|r| r.sign_in.as_ref())
        .map(|s| s.state.clone())
}

/// Steps (in real time too: the sign-in finishes on a thread of the engine) until `done` holds.
fn wait(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..1500 {
        if done(h.state()) {
            steps(h, 2);
            return;
        }
        h.step();
        std::thread::sleep(Duration::from_millis(4));
    }
    panic!("never: {what}");
}

#[test]
fn sign_in_in_the_browser_then_sign_out() {
    let p = fake_provider::start().unwrap();
    let mut h = app("en-US");
    click(&mut h, "Data source settings");
    wait(&mut h, "the list", |a| {
        a.cmd.source_settings.as_ref().is_some_and(|d| d.rows.is_some())
    });
    click(&mut h, &format!("SQL Server · {SERVER}"));
    click(&mut h, "Sign in…");
    type_into(&mut h, "Application ID", CLIENT_ID);
    type_into(&mut h, "Tenant", "contoso.example");
    type_into(&mut h, "Authority", &p.authority());
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Sign in"))
        .click();
    steps(&mut h, 3);
    let sent = last_sent(&h, "source.sign_in").expect("Sign in runs source.sign_in");
    assert_eq!(sent["kind"], "sqlserver");
    assert_eq!(sent["server"], SERVER);
    assert_eq!(sent["flow"], "browser");
    assert_eq!(sent["client_id"], CLIENT_ID);
    assert_eq!(sent["remember"], true);
    // the answer's page is the one opened, and offered again while the sign-in waits
    wait(&mut h, "the page to open", |a| {
        a.cmd.source_settings.as_ref().is_some_and(|d| d.opened.is_some())
    });
    let url = h
        .state()
        .cmd
        .source_settings
        .as_ref()
        .unwrap()
        .opened
        .clone()
        .unwrap();
    assert!(url.starts_with(&p.authority()), "{url}");
    wait(&mut h, "the pending sign-in", |a| {
        sign_in_state(a).as_deref() == Some("pending")
    });
    h.get_by_label("Open the sign-in page again");
    // the user signs in in the browser; the list follows
    assert_eq!(fake_provider::browse(&url).unwrap(), 200);
    wait(&mut h, "signed in", |a| {
        sign_in_state(a).as_deref() == Some("signed_in")
    });
    h.get_by_label(&format!("Signed in as {ACCOUNT}"));
    // the stored login gave way to the sign-in
    h.get_by_label("Organizational account");
    click(&mut h, "Sign out");
    let sent = last_sent(&h, "source.sign_out").expect("Sign out runs source.sign_out");
    assert_eq!(sent, json!({"kind": "sqlserver", "server": SERVER}));
    wait(&mut h, "signed out", |a| {
        a.cmd
            .source_settings
            .as_ref()
            .and_then(|d| d.rows.as_ref())
            .is_some_and(|rows| rows.iter().all(|r| r.source != SERVER || r.sign_in.is_none()))
    });
    // no token in what the UI sent or kept
    let sent = format!("{:?}", h.state().sent);
    assert!(p.issued().iter().all(|t| !sent.contains(t.as_str())));
}

#[test]
fn sign_in_speaks_french() {
    let mut h = app("fr-FR");
    click(&mut h, "Paramètres de source de données");
    wait(&mut h, "the list", |a| {
        a.cmd.source_settings.as_ref().is_some_and(|d| d.rows.is_some())
    });
    click(&mut h, &format!("SQL Server · {SERVER}"));
    click(&mut h, "Se connecter…");
    h.get_by_label("Dans le navigateur");
    h.get_by_label("Avec un code d'appareil");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("ID d'application"));
    h.get_by_label("Se déconnecter");
}
