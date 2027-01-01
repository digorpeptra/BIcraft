//! Options › Kept on this computer (`kept_page.rs`), over an engine session that keeps its things in a folder of the
//! test: what is there, what each button and each choice does, by the keyboard too, and what a server says.

use std::path::{Path, PathBuf};

use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell_for, steps};
use super::harness;
use crate::App;
use crate::options_dialog::Page;
use crate::shell::Caps;
use crate::tempdir::TempDir;

const KINDS: [(&str, &str); 5] = [
    ("Rows of loaded tables", "tables/#64.rows"),
    ("Sums and counts", "aggregations/#32.aggs"),
    ("What reports last showed", "last-state/#64.last"),
    ("Files already checked", "checked-files/#64.checked"),
    ("What refreshes read", "refreshes/#64.reads"),
];

fn file(home: &Path, pattern: &str) -> PathBuf {
    let digits = |s: &str| {
        s.replace("#64", &"0a".repeat(32))
            .replace("#32", &"0a".repeat(16))
    };
    home.join(digits(pattern))
}

/// The page over a session whose folder holds one file of 2 MB of each kind.
fn open(dir: &TempDir, lang: &str) -> Harness<'static, App> {
    let home = dir.join("kept");
    for (_, pattern) in KINDS {
        let f = file(&home, pattern);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, vec![0u8; 2 << 20]).unwrap();
    }
    let shell = engine_shell_for(Caps::DESKTOP, move |_| {
        let mut s = bicraft_engine::Session::new();
        s.set_kept_folder(home.clone());
        s.execute("model.new", &json!({"name": "Shop"})).unwrap();
        s
    });
    let mut app = App::new(lang, shell).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    show(&mut h);
    h
}

fn show(h: &mut Harness<'_, App>) {
    crate::options_dialog::open(h.state_mut(), Page::Kept);
    steps(h, 6);
}

fn there(dir: &TempDir) -> [bool; 5] {
    KINDS.map(|(_, p)| file(&dir.join("kept"), p).exists())
}

fn sent(h: &Harness<'_, App>) -> Vec<Value> {
    let sent = h.state().sent.iter().filter(|c| c.id == "view.kept");
    sent.map(|c| c.params.clone())
        .filter(|p| *p != json!({}))
        .collect()
}

#[test]
fn each_kind_is_listed_with_its_size_and_removed_by_its_button() {
    let dir = TempDir::new("ui-kept");
    let mut h = open(&dir, "en-US");
    assert_eq!(h.get_all_by_label("2.0 MB, 1 file").count(), 5);
    h.get_by_label("10.0 MB, 5 files");
    for (i, (label, _)) in KINDS.iter().enumerate() {
        h.get_by_label(&format!("Remove: {label}")).click();
        steps(&mut h, 6);
        let left: Vec<bool> = (0..5).map(|k| k > i).collect();
        assert_eq!(there(&dir).to_vec(), left, "{label}");
        assert_eq!(
            h.query_all_by_label("2.0 MB, 1 file").count(),
            4 - i + usize::from(i == 3)
        );
    }
    assert_eq!(h.get_all_by_label("Nothing kept").count(), 6);
}

#[test]
fn a_choice_waits_for_ok_then_turns_a_kind_off() {
    let dir = TempDir::new("ui-kept-off");
    let mut h = open(&dir, "en-US");
    h.get_by_label("What reports last showed").click();
    steps(&mut h, 3);
    assert_eq!(there(&dir), [true; 5]);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    assert_eq!(sent(&h), [json!({"kind": "last_state", "keep": false})]);
    assert_eq!(there(&dir), [true, true, false, true, true]);
    // said when the dialog opens again
    show(&mut h);
    let on = |h: &Harness<'_, App>, label: &str| {
        h.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    assert_eq!(
        KINDS.map(|(label, _)| on(&h, label)),
        [true, true, false, true, true]
    );
}

#[test]
fn the_keyboard_reaches_the_choices_and_the_limit_is_kept_in_french_too() {
    let dir = TempDir::new("ui-kept-keys");
    let mut h = open(&dir, "fr-FR");
    h.get_by_label("10,0 Mo, 5 fichiers");
    h.get_by_label("Lignes des tables chargées").focus();
    steps(&mut h, 2);
    // the box, its button, the next box, its button
    for _ in 0..3 {
        h.key_press(Key::Tab);
        steps(&mut h, 2);
    }
    assert!(h.get_by_label("Supprimer : Sommes et comptages").is_focused());
    h.key_press(Key::Enter);
    steps(&mut h, 6);
    assert_eq!(there(&dir), [true, false, true, true, true]);
    assert!(h.get_by_label("Supprimer : Sommes et comptages").is_focused());
    h.key_press_modifiers(Modifiers::SHIFT, Key::Tab);
    steps(&mut h, 2);
    assert!(h.get_by_label("Sommes et comptages").is_focused());
    h.key_press(Key::Space);
    steps(&mut h, 2);
    let d = h.state().cmd.options.as_ref().unwrap();
    assert_eq!(
        crate::options_dialog::calls(d)[0].params,
        json!({"kind": "aggregations", "keep": false})
    );

    h.get_by_label("Au plus, en tout").click();
    steps(&mut h, 4);
    h.get_by_label("16 Go").click();
    steps(&mut h, 4);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    let limit = std::fs::read_to_string(dir.join("kept/kept-limit-mb")).unwrap();
    assert_eq!(limit, "16384");
}

/// Nothing open: the page says so; a server says that it keeps nothing for its readers.
#[test]
fn the_page_says_why_it_has_no_list() {
    let mut h = harness(
        App::new(
            "en-US",
            engine_shell_for(Caps::DESKTOP, |_| bicraft_engine::Session::new()),
        ),
        (1400.0, 900.0),
    );
    steps(&mut h, 3);
    show(&mut h);
    h.get_by_label("Open a file to see what is kept.");

    let dir = TempDir::new("ui-kept-server");
    let root = dir.path().to_path_buf();
    let shell = engine_shell_for(Caps::DESKTOP, move |_| {
        let mut s = bicraft_engine::Session::server(bicraft_engine::ServerConfig::new(&root).unwrap());
        s.execute("model.new", &json!({"name": "Shop"})).unwrap();
        s
    });
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    show(&mut h);
    h.get_by_label_contains("a server keeps none for its readers");
    assert!(h.query_by_label("Remove all").is_none());
}

/// On the start screen, with no file open, the list is there and its buttons work, in a session of its own; what
/// is kept elsewhere is said, with where it is removed.
#[test]
fn the_list_needs_no_open_file() {
    let dir = TempDir::new("ui-kept-alone");
    let home = dir.join("kept");
    for (_, pattern) in KINDS {
        let f = file(&home, pattern);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, vec![0u8; 2 << 20]).unwrap();
    }
    let journals = dir.join("recovery");
    std::fs::create_dir_all(&journals).unwrap();
    std::fs::write(journals.join("x.jsonl"), vec![0u8; 3 << 20]).unwrap();
    let mut shell = super::fixed(Caps::DESKTOP, None);
    shell.without_file = Some(Box::new(move |id, p| {
        let mut s = bicraft_engine::Session::new();
        s.set_kept_folder(home.clone());
        s.set_recovery(Some(bicraft_engine::RecoveryConfig::new(&journals)));
        s.execute(id, p)
    }));
    let mut h = harness(App::new("en-US", shell), (1400.0, 900.0));
    steps(&mut h, 3);
    show(&mut h);
    h.get_by_label("10.0 MB, 5 files");
    h.get_by_label_contains("Unsaved edits: 3.0 MB, 1 file.");
    h.get_by_label_contains("Sign-ins: ");
    h.get_by_label("Remove all").click();
    steps(&mut h, 6);
    assert_eq!(there(&dir), [false; 5]);
    assert!(dir.join("recovery/x.jsonl").exists(), "not its to remove");
}
