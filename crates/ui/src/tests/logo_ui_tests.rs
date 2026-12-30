//! The logo's style (`logo.rs`): chosen from the theme's menu and Options by the keyboard, shown
//! at once on the window and its icon, kept by OK and dropped by Cancel, and there again at the
//! next start.

use std::cell::RefCell;
use std::rc::Rc;

use egui::accesskit::{Role, Toggled};
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::report_settings_ui_tests::ok;
use super::{MemStore, fixed, harness};
use crate::App;
use crate::logo::{self, Logo};
use crate::options_dialog::{Page, open};
use crate::shell::{Caps, Shell};

/// The logos given to the window's icon, in order.
type Given = Rc<RefCell<Vec<Logo>>>;

fn window(lang: &str, store: &MemStore) -> (Harness<'static, App>, Given) {
    let given = Given::default();
    let to = given.clone();
    let shell = Shell {
        prefs: Some(Box::new(store.clone())),
        set_icon: Some(Box::new(move |l| to.borrow_mut().push(l))),
        ..fixed(Caps::DESKTOP, None)
    };
    let mut h = harness(App::new(lang, shell), (1280.0, 900.0));
    steps(&mut h, 4);
    (h, given)
}

fn chosen(h: &Harness<'_, App>, name: &str) -> bool {
    h.get_by_role_and_label(Role::RadioButton, name)
        .accesskit_node()
        .toggled()
        == Some(Toggled::True)
}

#[test]
fn a_logo_shows_at_once_and_stays_after_a_restart() {
    let store = MemStore::default();
    let (mut h, given) = window("en-US", &store);
    assert_eq!(*given.borrow(), [Logo::Modern]);
    h.get_by_label("Theme options").click();
    steps(&mut h, 3);
    h.get_by_label("Logo…").click();
    steps(&mut h, 4);
    h.get_by_role_and_label(Role::RadioGroup, "Logo");
    assert!(chosen(&h, "Modern") && !chosen(&h, "Retro"));
    // the keyboard: Tab goes to the next style, Space takes it
    h.get_by_role_and_label(Role::RadioButton, "Modern").focus();
    steps(&mut h, 2);
    h.key_press(Key::Tab);
    steps(&mut h, 2);
    assert!(h.get_by_role_and_label(Role::RadioButton, "Retro").is_focused());
    h.key_press(Key::Space);
    steps(&mut h, 3);
    assert!(chosen(&h, "Retro") && !chosen(&h, "Modern"));
    assert_eq!(logo::current(&h.ctx), Logo::Retro);
    assert_eq!(*given.borrow(), [Logo::Modern, Logo::Retro]);
    // Cancel takes the window back
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert_eq!(logo::current(&h.ctx), Logo::Modern);
    assert_eq!(given.borrow().last(), Some(&Logo::Modern));
    assert_ne!(store.0.borrow()["logo"], "retro");
    // OK keeps it
    open(h.state_mut(), Page::Appearance);
    steps(&mut h, 3);
    h.get_by_role_and_label(Role::RadioButton, "Paper").click();
    steps(&mut h, 3);
    h.get_by_label("1 change, applied by OK");
    ok(&mut h);
    assert_eq!(store.0.borrow()["logo"], "paper");
    // the next start
    let (h, given) = window("en-US", &store);
    assert_eq!(logo::current(&h.ctx), Logo::Paper);
    assert_eq!(*given.borrow(), [Logo::Paper]);
    // a style of another version: the main one
    *store.0.borrow_mut() = json!({"logo": "hologram", "theme": "dark"});
    let (h, _) = window("en-US", &store);
    assert_eq!(logo::current(&h.ctx), Logo::Modern);
    assert_eq!(h.state().prefs.theme, crate::theme::Brightness::Dark);
}

#[test]
fn the_styles_have_their_names_in_french_and_the_arrows_go_through_them() {
    let (mut h, _) = window("fr-FR", &MemStore::default());
    open(h.state_mut(), Page::Appearance);
    steps(&mut h, 3);
    for logo in Logo::ALL {
        h.get_by_role_and_label(Role::RadioButton, logo.label(crate::i18n::Lang::Fr));
    }
    h.get_by_role_and_label(Role::RadioButton, "Moderne").focus();
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::NONE, Key::ArrowRight);
    steps(&mut h, 2);
    assert!(h.get_by_role_and_label(Role::RadioButton, "Rétro").is_focused());
}

/// Without a shell's own way (the desktop window), the icon goes to the window itself.
#[test]
fn the_desktops_window_takes_the_logo_as_its_icon() {
    let shell = fixed(Caps::DESKTOP, None);
    let mut app = App::new("en-US", shell);
    app.set_logo(Logo::Bevel);
    let ctx = egui::Context::default();
    let mut icon = None;
    for _ in 0..3 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            app.logic(ui.ctx());
            app.ui(ui);
        });
        out.textures_delta.clear();
        for c in out.viewport_output.values().flat_map(|v| &v.commands) {
            if let egui::ViewportCommand::Icon(i) = c {
                assert!(icon.is_none(), "given once");
                icon = i.clone();
            }
        }
    }
    let want = Logo::Bevel.window_icon(logo::window_px(&ctx)).unwrap();
    assert!(icon.is_some_and(|i| *i == want));
}

/// `ui.set` and `ui.inspect`, as for the theme.
#[test]
fn the_control_channel_sets_the_logo() {
    let (mut h, _) = window("en-US", &MemStore::default());
    let set = |h: &mut Harness<'_, App>, v: Value| crate::control::set(h.state_mut(), &v);
    set(&mut h, json!({"logo": "glass"})).unwrap();
    assert_eq!(h.state().prefs.logo, Logo::Glass);
    let e = set(&mut h, json!({"logo": "purple"})).unwrap_err();
    assert!(e.contains("glass"), "{e}");
}
