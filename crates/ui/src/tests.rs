//! UI-level tests of the shared app, independent of the shells' sources: snapshots are handed
//! over by a fixed source (`fixed`) or set by hand. The shells' own tests (the engine source,
//! the server client, files on disk) are in `apps/bicraft-desktop/src/tests.rs`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_engine::Session;
use egui::{Event, FontId, Modifiers, PointerButton, Pos2, Vec2, pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::App;
use crate::app::Tab;
use crate::diagram;
use crate::shell::{Caps, Shell};
use crate::source::{Driver, Link, Loaded, Origin, Request, Running, Update};

thread_local! {
    /// Hits of the page drawn whose action was copied or whose visual was looked up by the
    /// overlays' scans (`crate::drill`, `crate::decomp_ui`).
    pub(crate) static HIT_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A driven source that ignores requests.
struct Idle;

impl Driver for Idle {
    fn request(&self, _r: Request) {}
}

/// A shell with `caps` whose every source sends `loaded` once.
fn fixed(caps: Caps, loaded: Option<Loaded>) -> Shell {
    Shell::new(caps, move |_origin, link| {
        if let Some(l) = &loaded {
            link.send(Update::Snapshot(l.clone()));
        }
        Running::Driven(Box::new(Idle))
    })
}

fn loaded(snap: Value) -> Loaded {
    Loaded {
        snap: Arc::new(snap),
        assets: Arc::new(HashMap::new()),
        seq: 1,
    }
}

/// The app in a test window. Its platform is Windows whatever the host's, so the labels the tests
/// read name their keys the same on every runner (crate::chord_label); a test sets another.
fn harness(app: App, size: (f32, f32)) -> Harness<'static, App> {
    let h = Harness::builder()
        .with_size(egui::vec2(size.0, size.1))
        .build_ui_state(
            |ui, app: &mut App| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        );
    h.ctx.set_os(egui::os::OperatingSystem::Windows);
    h
}

/// A left click at `pos`.
fn click(h: &mut Harness<'_, App>, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event_modifiers(
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
            Modifiers::NONE,
        );
        h.step();
    }
}

/// A window showing a snapshot set by hand (no source).
fn with_snapshot(snap: Value, size: (f32, f32)) -> Harness<'static, App> {
    let mut app = App::new("en-US", fixed(Caps::DESKTOP, None));
    app.loaded = Some(loaded(snap));
    app.tab = Tab::Model;
    let mut h = harness(app, size);
    h.step();
    h.step();
    h
}

/// A report with a slicer, a card and a column chart over a literal table, and its model: the
/// session's snapshot once every visual has its data.
fn shop_snapshot() -> Loaded {
    let mut s = Session::new();
    let sales =
        r#"#table({"Category", "Amount"}, {{"Wheels", 100}, {"Wheels", 50}, {"Toys", 5}, {"Games", 20}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Category", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])", "format_string": "#,0"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Broken", "expression": "SUM(Sales[Nope])", "force": true}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for (ty, rect, fields) in [
        (
            "slicer",
            [20, 20, 220, 260],
            json!([{"role": "Values", "field": "Sales[Category]"}]),
        ),
        (
            "card",
            [260, 20, 240, 120],
            json!([{"role": "Values", "field": "[Total]"}]),
        ),
        (
            "clusteredColumnChart",
            [260, 160, 600, 400],
            json!([{"role": "Category", "field": "Sales[Category]"}, {"role": "Y", "field": "[Total]"}]),
        ),
    ] {
        s.execute(
            "visual.add",
            &json!({"page": page, "visual_type": ty, "x": rect[0], "y": rect[1], "width": rect[2],
                    "height": rect[3], "fields": fields}),
        )
        .unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let snap = s.snapshot();
        s.background_work();
        if !bicraft_engine::watch::data_pending(&snap) {
            let assets = s.snapshot_assets().into_iter().map(|a| (a.id, a.bytes)).collect();
            return Loaded {
                snap: Arc::new(snap),
                assets: Arc::new(assets),
                seq: 1,
            };
        }
        assert!(Instant::now() < deadline, "the visuals never got their data");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The app of a shell with `caps` showing `loaded` (opened as `shop.pbip`), pages rendered on the
/// test thread.
fn shell_app(caps: Caps, loaded: &Loaded, lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, fixed(caps, Some(loaded.clone()))).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1280.0, 800.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    assert!(h.state().shown.is_some(), "the page was never drawn");
    h.step();
    h
}

/// Everything a frame sends to the GPU: the tessellated meshes (positions, texture coordinates,
/// colours, textures, clip rectangles), the font atlas they sample and the page's image. Two
/// frames with the same values draw the same pixels.
fn frame(h: &Harness<'_, App>) -> (String, Vec<u8>, Vec<u8>) {
    let out = h.output();
    let prims = h.ctx.tessellate(out.shapes.clone(), out.pixels_per_point);
    let mut meshes = String::new();
    for p in &prims {
        meshes.push_str(&format!("{:?}\n", p.clip_rect));
        match &p.primitive {
            egui::epaint::Primitive::Mesh(m) => {
                meshes.push_str(&format!("{:?} {:?}\n", m.texture_id, m.indices));
                for v in &m.vertices {
                    meshes.push_str(&format!("{:?} {:?} {:?}\n", v.pos, v.uv, v.color));
                }
            }
            egui::epaint::Primitive::Callback(_) => meshes.push_str("callback\n"),
            egui::epaint::Primitive::Clear(r) => meshes.push_str(&format!("clear {r:?}\n")),
        }
    }
    let atlas = h.ctx.fonts(|f| f.image());
    let atlas: Vec<u8> = atlas.pixels().iter().flat_map(|c| c.to_array()).collect();
    let page = match &h.state().shown {
        Some((_, Ok(img))) => img.rgba.clone(),
        _ => Vec::new(),
    };
    (meshes, atlas, page)
}

/// The desktop's and the browser's shells draw the same frames: the same fonts, the same layout,
/// the same page, in every tab, in both languages, light and dark. Their only differences are
/// inside the File menu (closed here) and the title setter (the title is the same).
#[test]
fn the_desktop_and_the_browser_draw_the_same_frames() {
    let snap = shop_snapshot();
    for (lang, dark) in [("en-US", false), ("fr-FR", false), ("en-US", true)] {
        let mut desktop = shell_app(Caps::DESKTOP, &snap, lang);
        let mut browser = shell_app(Caps::BROWSER, &snap, lang);
        for tab in [Tab::Report, Tab::Model, Tab::Data] {
            for h in [&mut desktop, &mut browser] {
                if dark {
                    h.state_mut().set_theme(crate::theme::Brightness::Dark);
                }
                h.state_mut().tab = tab;
                h.step();
                h.step();
                h.step();
            }
            let (a, b) = (frame(&desktop), frame(&browser));
            assert!(!a.0.is_empty() && !a.1.is_empty());
            assert!(a.0 == b.0, "{lang} {tab:?}: the meshes differ");
            assert!(a.1 == b.1, "{lang} {tab:?}: the font atlases differ");
            assert!(a.2 == b.2, "{lang} {tab:?}: the pages differ");
        }
        assert_eq!(desktop.state().title(), browser.state().title());
    }
}

/// The fonts are the bundled Selawik faces, whichever shell runs: their metrics, not egui's
/// default Ubuntu Light; headings are semibold.
#[test]
fn the_ui_text_is_selawik() {
    let mut h = with_snapshot(json!({}), (400.0, 300.0));
    h.step();
    let fd = crate::fonts::definitions();
    assert_eq!(fd.families[&egui::FontFamily::Proportional][0], "Selawik");
    let w = |family: egui::FontFamily| {
        h.ctx
            .fonts_mut(|f| f.glyph_width(&FontId::new(20.0, family), 'W'))
    };
    let (regular, bold) = (w(egui::FontFamily::Proportional), w(crate::fonts::bold()));
    assert!(regular > 0.0 && bold > regular, "{regular} {bold}");
    let heading = h.ctx.style_of(egui::Theme::Light).text_styles[&egui::TextStyle::Heading]
        .family
        .clone();
    assert_eq!(heading, crate::fonts::semibold());
}

/// Every character the UI's own strings use has a glyph in the app's fonts (no missing-glyph box
/// in either shell): the arrows, `▶`, `●`, `Σ`, `ƒ`, `✔`, `×`…
#[test]
fn every_character_the_ui_uses_has_a_glyph() {
    let sources = [
        include_str!("app.rs"),
        include_str!("backstage.rs"),
        include_str!("page_tabs.rs"),
        include_str!("actions.rs"),
        include_str!("model_view.rs"),
        include_str!("diagram.rs"),
        include_str!("i18n.rs"),
        include_str!("pages.rs"),
        include_str!("registry.rs"),
        include_str!("registry_table.rs"),
        include_str!("ribbon.rs"),
        include_str!("menus.rs"),
        include_str!("form.rs"),
        include_str!("palette.rs"),
        include_str!("panes.rs"),
        include_str!("answer.rs"),
        include_str!("chord_label.rs"),
    ];
    let mut chars: Vec<char> = sources
        .iter()
        .flat_map(|s| s.lines())
        .filter(|l| !l.trim_start().starts_with("//"))
        // and every letter of the languages offered (docs/dev/translating.md)
        // but those whose letters come from a font found
        .chain(
            crate::i18n::Lang::all()
                .into_iter()
                .filter(|l| !l.needs_face())
                .flat_map(|l| [l.name(), l.letters()]),
        )
        .flat_map(str::chars)
        .filter(|c| !c.is_ascii() && !c.is_control())
        .collect();
    chars.sort_unstable();
    chars.dedup();
    assert!(chars.contains(&'→') && chars.contains(&'Σ'), "{chars:?}");
    // the cmaps of each family's faces (egui's own `has_glyph` reports the face holding its
    // replacement glyph, Hack, as missing)
    let fd = crate::fonts::definitions();
    for family in [
        egui::FontFamily::Proportional,
        egui::FontFamily::Monospace,
        crate::fonts::semibold(),
        crate::fonts::bold(),
    ] {
        let faces: Vec<skrifa::charmap::Charmap<'_>> = fd.families[&family]
            .iter()
            .map(|k| {
                skrifa::MetadataProvider::charmap(
                    &skrifa::FontRef::new((*fd.font_data[k].font).as_ref()).unwrap(),
                )
            })
            .collect();
        let missing: Vec<char> = chars
            .iter()
            .copied()
            .filter(|c| !faces.iter().any(|f| f.map(*c).is_some()))
            .collect();
        assert!(missing.is_empty(), "{family:?} lacks {missing:?}");
    }
}

/// Home has no file command: they are in the File view, where Quit shows on the desktop only and
/// Reload in both shells; Ctrl+O does nothing in the browser.
#[test]
fn the_file_commands_are_in_the_file_view_and_follow_the_shell() {
    let snap = loaded(json!({"model": {"name": "M", "tables": []}}));
    for caps in [Caps::DESKTOP, Caps::BROWSER] {
        let picked = Rc::new(RefCell::new(0usize));
        let mut shell = fixed(caps, Some(snap.clone()));
        let p = Rc::clone(&picked);
        shell.pick_file = Some(Box::new(move |_, slot| {
            *p.borrow_mut() += 1;
            *slot.borrow_mut() = Some(None);
        }));
        let mut app = App::new("en-US", shell);
        app.open_path(Path::new("m.bim"));
        let mut h = harness(app, (1100.0, 600.0));
        h.step();
        h.step();
        h.get_by_label("Home").click();
        h.step();
        h.step();
        assert_eq!(h.state().ribbon_tab, crate::app::RibbonTab::Home);
        for item in ["Open…", "Recent files", "Reload the file", "Quit", "Dark"] {
            assert!(h.query_by_label(item).is_none(), "{item} with {caps:?}");
        }
        h.key_press_modifiers(Modifiers::COMMAND, egui::Key::O);
        h.step();
        assert_eq!(*picked.borrow(), usize::from(caps == Caps::DESKTOP), "{caps:?}");
        h.state_mut().backstage = Some(crate::backstage::Backstage::new(crate::backstage::Page::Info));
        h.step();
        h.step();
        assert_eq!(h.query_by_label("Quit").is_some(), caps == Caps::DESKTOP);
        assert!(h.query_all_by_label("Reload the file").count() >= 1);
    }
}

/// A store kept in memory (tests).
#[derive(Clone, Default)]
pub(super) struct MemStore(pub(super) Rc<RefCell<Value>>);

impl crate::shell::PrefsStore for MemStore {
    fn load(&self) -> Value {
        self.0.borrow().clone()
    }
    fn save(&self, v: &Value) -> Result<(), String> {
        *self.0.borrow_mut() = v.clone();
        Ok(())
    }
}

/// A store whose every call fails (blocked storage).
struct Blocked;

impl crate::shell::PrefsStore for Blocked {
    fn load(&self) -> Value {
        Value::Null
    }
    fn save(&self, _v: &Value) -> Result<(), String> {
        Err("storage is blocked".into())
    }
}

/// Light by default; the title row's toggle switches to dark, and a new window in the same
/// store starts dark; the ribbon's collapsed state and the tab are kept too. A blocked store
/// gives the defaults.
#[test]
fn light_by_default_and_the_dark_toggle_is_kept() {
    use crate::theme::{Brightness, Tokens};
    let store = MemStore::default();
    let mut shell = fixed(Caps::BROWSER, None);
    shell.prefs = Some(Box::new(store.clone()));
    let mut h = harness(App::new("en-US", shell), (1000.0, 600.0));
    h.step();
    h.step();
    assert_eq!(h.state().prefs.theme, Brightness::Light);
    assert!(!h.ctx.global_style().visuals.dark_mode);
    assert_eq!(Tokens::get(&h.ctx), Tokens::light());
    h.get_by_label("Dark mode").click();
    h.step();
    h.step();
    assert_eq!(h.state().prefs.theme, Brightness::Dark);
    assert!(h.ctx.global_style().visuals.dark_mode);
    assert_eq!(h.ctx.global_style().visuals.panel_fill, Tokens::dark().chrome);
    h.get_by_label("Model view").click();
    h.step();
    // the tab shown pressed by the keyboard or a screen reader collapses the ribbon
    h.get_by_label("Modeling").click_accesskit();
    h.step();
    h.step();
    assert!(h.state().prefs.ribbon_collapsed);
    assert_eq!(store.0.borrow()["theme"], "dark");

    let mut shell = fixed(Caps::BROWSER, None);
    shell.prefs = Some(Box::new(store.clone()));
    let mut h = harness(App::new("en-US", shell), (1000.0, 600.0));
    h.step();
    h.step();
    h.step();
    assert!(h.ctx.global_style().visuals.dark_mode);
    assert_eq!(h.state().tab, Tab::Model);
    assert!(h.state().prefs.ribbon_collapsed);
    h.get_by_label("Light mode");

    let mut shell = fixed(Caps::BROWSER, None);
    shell.prefs = Some(Box::new(Blocked));
    let mut h = harness(App::new("en-US", shell), (1000.0, 600.0));
    h.step();
    h.step();
    h.get_by_label("Dark mode").click();
    h.step();
    h.step();
    assert!(
        h.ctx.global_style().visuals.dark_mode,
        "a blocked store still toggles"
    );
}

/// The chrome: the title row's file and pills, the tabs, the status bar's page, role-free local
/// file, the last command in words for a few seconds; ids and the revision only for a developer.
#[test]
fn the_chrome_shows_the_file_and_its_state() {
    let snap = loaded(
        json!({"revision": 7, "source": {"path": "C:/data/Sales.pbix", "format": "pbix"},
        "dirty": {"model": true, "report": false}, "model": {"tables": []},
        "last_command": {"id": "file.save", "ok": true, "error": null, "at_ms": 1}}),
    );
    let mut app = App::new("en-US", fixed(Caps::BROWSER, Some(snap)));
    app.open_path(Path::new("Sales.pbix"));
    let mut h = harness(app, (1200.0, 700.0));
    h.step();
    h.step();
    // what was there when the file arrived is not news; a command after it is
    assert!(h.query_by_label_contains("✓").is_none());
    let loaded = h.state_mut().loaded.as_mut().unwrap();
    Arc::make_mut(&mut loaded.snap)["last_command"] =
        json!({"id": "measure.add", "ok": false, "error": "x", "at_ms": 2});
    h.step();
    h.step();
    // the title row and the document tab
    assert_eq!(h.query_all_by_label("Sales.pbix").count(), 2);
    h.get_by_label("PBIX");
    h.get_by_label("Unsaved changes");
    h.get_by_label("Failed: New measure: x");
    assert!(h.query_by_label("rev 7").is_none());
    assert!(h.query_by_label_contains("measure.add").is_none());
    // the words go after their time (6 s), the state stays
    for _ in 0..40 {
        h.step();
    }
    assert!(h.query_by_label("Failed: New measure: x").is_none());
    h.get_by_label("Unsaved changes");
    h.state_mut().prefs.developer = true;
    h.step();
    h.step();
    h.get_by_label("rev 7");
    h.get_by_label("Failed: measure.add: x");
    // a local file has no connection to show
    assert!(h.query_by_label("live").is_none());
    for tab in ["Home", "Insert", "Modeling", "Design", "Analyze", "View"] {
        h.get_by_label(tab);
    }
}

/// The connection pill is a server document's, and follows its source: a refused command leaves
/// it live, a failure of the source turns it offline until the next snapshot. A local file never
/// shows one, whatever the error.
#[test]
fn the_connection_pill_follows_the_source_not_the_errors() {
    let snap = || loaded(json!({"revision": 1, "model": {"tables": []}}));
    let shown = |h: &Harness<'_, App>| {
        ["live", "offline", "connecting"]
            .into_iter()
            .filter(|s| h.query_by_label(s).is_some())
            .collect::<Vec<_>>()
    };
    let open = |remote: bool| {
        let link: std::rc::Rc<std::cell::RefCell<Option<Link>>> = Default::default();
        let keep = link.clone();
        let shell = Shell::new(Caps::BROWSER, move |_origin, l| {
            l.send(Update::Snapshot(snap()));
            *keep.borrow_mut() = Some(l);
            Running::Driven(Box::new(Idle))
        });
        let mut app = App::new("en-US", shell);
        if remote {
            app.open_origin(Origin::Workspace {
                ws: "w".into(),
                file: "a.pbip".into(),
            });
        } else {
            app.open_path(Path::new("a.pbip"));
        }
        let mut h = harness(app, (1200.0, 700.0));
        h.step();
        h.step();
        (h, link)
    };
    let (mut h, link) = open(true);
    let send = |u| link.borrow().as_ref().unwrap().send(u);
    assert_eq!(shown(&h), ["live"]);
    send(Update::Interacted(Err("refused".into())));
    h.step();
    h.step();
    assert!(h.state().error.is_some());
    assert_eq!(shown(&h), ["live"], "a refusal is not a lost connection");
    send(Update::Error("cannot reach the server".into()));
    h.step();
    h.step();
    h.state_mut().error = None;
    h.step();
    assert_eq!(shown(&h), ["offline"], "the message closed, still offline");
    send(Update::Snapshot(snap()));
    h.step();
    h.step();
    assert_eq!(shown(&h), ["live"]);

    let (mut h, link) = open(false);
    link.borrow()
        .as_ref()
        .unwrap()
        .send(Update::Error("no such file".into()));
    h.step();
    h.step();
    assert!(h.state().error.is_some());
    assert!(shown(&h).is_empty());
}

/// `✓` and `✕` (the viewer's marks) come from the bundled symbol face, in every family.
#[test]
fn check_and_cross_are_the_symbol_faces() {
    let fd = crate::fonts::definitions();
    let face = skrifa::MetadataProvider::charmap(&skrifa::FontRef::new(crate::fonts::SYMBOLS_TTF).unwrap());
    for c in ['✓', '✕', '✖', '⚠', '●', '▶'] {
        assert!(face.map(c).is_some(), "the subset lacks {c}");
    }
    for family in [
        egui::FontFamily::Proportional,
        crate::fonts::semibold(),
        crate::fonts::bold(),
    ] {
        let faces = &fd.families[&family];
        let first = faces
            .iter()
            .find(|k| {
                skrifa::FontRef::new((*fd.font_data[*k].font).as_ref())
                    .is_ok_and(|f| skrifa::MetadataProvider::charmap(&f).map('✓').is_some())
            })
            .unwrap();
        assert_eq!(first, "NotoSansSymbols2-subset", "{family:?}");
    }
}

/// The pages' fonts are the bundled faces in every shell (the render thread too), so a page the
/// desktop draws equals the browser's: no system face is in the book.
#[test]
fn pages_use_the_bundled_fonts_everywhere() {
    let book = crate::pages::font_book();
    for f in [
        "arial",
        "segoe ui symbol",
        "calibri",
        "dejavu sans",
        "liberation sans",
    ] {
        assert!(!book.has_family(f), "{f} comes from the system");
    }
    let snap = shop_snapshot();
    let key = crate::pages::Key::new(snap.seq, 0, 1.0);
    let sync = crate::pages::render(&snap.snap, &snap.assets, &crate::pages::font_book(), key).unwrap();
    // the render thread (what the shells run)
    let mut pages = crate::pages::Pages::threaded(Arc::new(|| {}), None);
    let deadline = Instant::now() + Duration::from_secs(60);
    let threaded = loop {
        if let Some((k, Ok(img))) = pages.get(&snap, key)
            && k == key
        {
            break img;
        }
        assert!(Instant::now() < deadline, "the render thread never answered");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!((threaded.width, threaded.height), (sync.width, sync.height));
    assert!(
        threaded.rgba == sync.rgba,
        "the render thread draws what the browser draws"
    );
}

/// G43: a report in Chinese characters asks the shell once for a face, in the model's language
/// before the app's; until it comes they are boxes, then the page and the app's own text draw with
/// it. A character no face has is said once, in words, in the status line.
#[test]
fn text_the_bundled_faces_lack_draws_with_the_face_the_shell_finds() {
    use bicraft_render::fallback::{Ask, FoundFace, stand_in};
    const WIDE: &str = "\u{4e2d}\u{4e2d}\u{4e2d}\u{4e2d}";
    type Asked = Rc<RefCell<Vec<(Ask, crate::shell::FacesFound)>>>;
    let mut shown = shop_snapshot();
    let mut snap = (*shown.snap).clone();
    let name = snap["report"]["pages"][0]["display_name"].clone();
    snap["report"]["pages"][0]["display_name"] = json!(WIDE);
    snap["model"]["culture"] = json!("ja-JP");
    let text = snap.to_string().replace("Wheels", WIDE);
    shown.snap = Arc::new(serde_json::from_str(&text).unwrap());
    assert_ne!(name, json!(WIDE));

    for (on_server, words) in [(false, "Installez une police"), (true, "--font-dir")] {
        let asked: Asked = Rc::default();
        let mut shell = fixed(Caps::DESKTOP, Some(shown.clone()));
        let to = Rc::clone(&asked);
        shell.find_faces = Some(crate::shell::FindFaces {
            find: Box::new(move |ask, found| to.borrow_mut().push((ask, found))),
            on_server,
        });
        let mut app = App::new("fr-FR", shell).with_sync_render();
        app.open_path(Path::new("shop.pbip"));
        // the characters are boxes on purpose until their face comes
        let mut h = Harness::builder()
            .with_size(egui::vec2(1280.0, 800.0))
            .allow_missing_glyphs()
            .build_ui_state(
                |ui, app: &mut App| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        let settle = |h: &mut Harness<'static, App>| {
            for _ in 0..20 {
                h.step();
            }
        };
        let page = |h: &Harness<'static, App>| match &h.state().shown {
            Some((_, Ok(img))) => img.rgba.clone(),
            _ => panic!("the page was never drawn"),
        };
        let width = |h: &Harness<'static, App>| {
            h.ctx.fonts_mut(|f| {
                f.layout_no_wrap(WIDE.into(), FontId::proportional(14.0), egui::Color32::BLACK)
                    .size()
                    .x
            })
        };
        settle(&mut h);
        let (boxes, boxed) = (page(&h), width(&h));
        let (ask, found) = asked.borrow_mut().pop().expect("a face is asked for");
        assert!(asked.borrow().is_empty(), "one search at a time");
        assert!(
            !crate::control::idle(h.state()),
            "a screenshot waits for the face"
        );
        assert_eq!(ask.chars, ['\u{4e2d}']);
        assert_eq!(ask.languages[..2], ["ja-JP", "fr-FR"]);
        let face = FoundFace {
            name: "found".into(),
            data: Arc::new(stand_in("Found", &['\u{4e2d}'], 'l').unwrap()),
            index: 0,
        };
        found(vec![(Arc::new(face), ask.chars.clone())]);
        settle(&mut h);
        assert_ne!(page(&h), boxes, "the page draws with the face");
        assert!(
            width(&h) < boxed,
            "the app's own text too: {} < {boxed}",
            width(&h)
        );
        // then a bold one for the titles: there is none, and they keep this one
        let (bold, none) = asked.borrow_mut().pop().expect("a bold face is asked for");
        assert!(bold.bold && !ask.bold);
        assert_eq!(bold.chars, ask.chars);
        none(Vec::new());
        settle(&mut h);
        assert!(asked.borrow().is_empty(), "nothing more to ask");
        assert!(crate::control::idle(h.state()));
        assert!(h.state().status.is_empty(), "{}", h.state().status);

        // another character, which nobody has: said once
        let told = |h: &Harness<'static, App>| h.state().status.contains(words);
        assert!(!told(&h));
        for (c, says) in [("\u{6587}", true), ("\u{5b57}", false)] {
            h.state_mut().status = c.into();
            settle(&mut h);
            let (ask, found) = asked.borrow_mut().pop().expect("the status line's character");
            assert_eq!(ask.chars, [c.chars().next().unwrap()]);
            h.state_mut().status.clear();
            found(Vec::new());
            settle(&mut h);
            assert_eq!(told(&h), says, "{}", h.state().status);
        }
    }
}

/// Without a shell that finds faces, and with one but no text that needs it, the frames are the
/// same: nothing is asked for.
#[test]
fn a_report_in_bundled_characters_asks_for_no_face() {
    let snap = shop_snapshot();
    let plain = frame(&shell_app(Caps::DESKTOP, &snap, "en-US"));
    let mut shell = fixed(Caps::DESKTOP, Some(snap.clone()));
    shell.find_faces = Some(crate::shell::FindFaces {
        find: Box::new(|ask, _| panic!("asked for {ask:?}")),
        on_server: false,
    });
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1280.0, 800.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    h.step();
    let (_, _, page) = frame(&h);
    assert!(
        !page.is_empty() && page == plain.2,
        "the page draws the same pixels"
    );
}

/// The window's pages draw subpixel text below the high-DPI threshold only, and it moves no
/// text or hit region; above it they are the grayscale pages `bicraft-cli render` draws.
#[test]
fn pages_draw_subpixel_text_below_high_dpi_only() {
    use crate::pages::{Key, LCD_TEXT_BELOW, font_book, lcd_text, render};
    assert!(lcd_text(0.6) && lcd_text(1.0) && lcd_text(1.5));
    assert!(!lcd_text(LCD_TEXT_BELOW) && !lcd_text(2.0) && !lcd_text(f32::NAN));
    let snap = shop_snapshot();
    let fonts = font_book();
    let plain = |scale: f32| {
        let opts = bicraft_render::RenderOptions {
            scale,
            hits: true,
            raw: true,
            system_fonts: false,
            ..bicraft_render::RenderOptions::default()
        };
        bicraft_render::render_page(&snap.snap, 0, &*snap.assets, &fonts, &opts).unwrap()
    };
    for scale in [0.6f32, 1.0, 1.5, 2.0] {
        let page = render(&snap.snap, &snap.assets, &fonts, Key::new(snap.seq, 0, scale)).unwrap();
        let gray = plain(scale);
        assert_eq!(page.hits, gray.hits, "scale {scale}: hit map");
        assert_eq!(
            page.rgba == gray.rgba,
            scale >= LCD_TEXT_BELOW,
            "scale {scale}: subpixel text"
        );
    }
}

/// The browser shell sets the title through its own setter (`document.title`), like the viewer's
/// page: `● file`, with `· rev N` for a developer.
#[test]
fn the_title_is_the_viewers() {
    let titles = Rc::new(RefCell::new(Vec::<String>::new()));
    let snap = loaded(json!({"revision": 7, "source": {"path": "C:\\data\\Sales.pbix"},
        "dirty": {"model": true, "report": false}, "model": {"tables": []}}));
    let mut shell = fixed(Caps::BROWSER, Some(snap));
    let t = Rc::clone(&titles);
    shell.set_title = Some(Box::new(move |_, title| t.borrow_mut().push(title.to_string())));
    let mut app = App::new("en-US", shell);
    assert_eq!(app.window_title(), "BIcraft");
    app.open_path(Path::new("Sales.pbix"));
    let mut h = harness(app, (800.0, 600.0));
    h.step();
    h.step();
    assert_eq!(h.state().title(), "● Sales.pbix");
    assert_eq!(titles.borrow().last().map(String::as_str), Some("● Sales.pbix"));
    h.state_mut().prefs.developer = true;
    h.step();
    assert_eq!(h.state().title(), "● Sales.pbix · rev 7");
}

/// A snapshot without a report (a `.bim`): no error, no page list, the viewer's empty state in
/// the Report tab; the Model tab draws the model.
#[test]
fn a_model_only_snapshot_has_a_neutral_report_tab() {
    let snap = loaded(json!({"report": null, "model": {"name": "M", "tables": [
        {"name": "T", "columns": [{"name": "a", "data_type": "int64"}], "measures": []}], "relationships": []}}));
    let mut app = App::new("fr-FR", fixed(Caps::BROWSER, Some(snap)));
    app.open_path(Path::new("m.bim"));
    let mut h = harness(app, (900.0, 600.0));
    h.step();
    h.step();
    h.get_by_label("Pas de rapport dans ce fichier");
    assert!(h.state().error.is_none());
    assert!(h.state().page_names().is_empty());
    h.state_mut().tab = Tab::Model;
    h.step();
    h.step();
    assert!(h.state().model_view.diagram().is_some());
}

#[test]
fn huge_and_damaged_models_never_panic() {
    // 400 tables (300 drawn), 5,000 measures, 2,000 relationships
    let tables: Vec<Value> = (0..400)
        .map(|i| {
            let measures: Vec<Value> = (0..if i < 100 { 50 } else { 0 })
                .map(|k| json!({"name": format!("M{k}"), "expression": format!("SUM(T{i}[a]) * {k}"), "valid": k % 7 != 0}))
                .collect();
            json!({"name": format!("T{i}"), "hidden": i % 9 == 0, "columns": [
                {"name": "k", "data_type": "int64"}, {"name": "a", "data_type": "double", "calculated": true},
                {"name": "b", "data_type": "string", "hidden": true}], "measures": measures})
        })
        .collect();
    let rels: Vec<Value> = (1..2001)
        .map(|i| {
            json!({"from_table": format!("T{}", i % 400), "from_column": "a", "to_table": format!("T{}", (i * 7) % 400),
                   "to_column": "k", "active": i % 3 != 0, "cross_filter": if i % 5 == 0 { "both" } else { "single" },
                   "from_cardinality": "many", "to_cardinality": "one"})
        })
        .collect();
    let n_meas: usize = tables
        .iter()
        .map(|t| t["measures"].as_array().map_or(0, Vec::len))
        .sum();
    assert_eq!(n_meas, 5000);
    let mut h = with_snapshot(
        json!({"model": {"name": "Huge", "tables": tables, "relationships": rels, "truncated": true}}),
        (1400.0, 900.0),
    );
    let d = h.state().model_view.diagram().unwrap();
    assert_eq!(d.cards.len(), diagram::MAX_TABLES);
    assert!(d.links.len() <= diagram::MAX_RELS);
    h.get_by_label("drawing the first 300 tables");
    // zoom all the way in and out, sweep the pointer, fit, click
    let c = h.state().model_view.canvas.center();
    for z in [8.0, 8.0, 8.0, 0.1, 0.1, 0.1, 0.1, 2.0] {
        h.hover_at(c);
        h.event(Event::Zoom(z));
        h.step();
        let zoom = h.state().model_view.zoom;
        assert!((crate::model_view::MIN_ZOOM..=crate::model_view::MAX_ZOOM).contains(&zoom));
    }
    for i in 0..20 {
        h.hover_at(c + Vec2::new(i as f32 * 25.0 - 250.0, i as f32 * 15.0 - 150.0));
        h.step();
    }
    h.get_by_label("Fit to window").click();
    h.step();
    click(&mut h, c);
    h.step();

    // damaged snapshots: shown as a message or an empty diagram, never a panic
    for snap in [
        json!({}),
        json!({"model": null}),
        json!({"model": {"tables": "x", "relationships": {}}}),
        json!({"model": {"tables": [null, 3, {"name": null, "columns": [1, {"name": 2}], "measures": "m"}],
                         "relationships": [{"from_table": 1}, null]}}),
        json!({"model": {"name": "Empty", "tables": [], "relationships": []}}),
    ] {
        let mut h = with_snapshot(snap, (800.0, 600.0));
        click(&mut h, pos2(400.0, 300.0));
        h.step();
    }
}

#[test]
fn show_all_expands_a_card() {
    let mut cols: Vec<Value> = (0..30)
        .map(|i| json!({"name": format!("C{i}"), "data_type": "int64"}))
        .collect();
    cols.push(json!({"name": "K", "data_type": "string"}));
    let m = json!({"name": "Wide", "tables": [{"name": "Wide", "columns": cols, "measures": []}], "relationships": []});
    let mut h = with_snapshot(json!({"model": m}), (1000.0, 1200.0));
    let more = {
        let d = h.state().model_view.diagram().unwrap();
        assert_eq!(d.cards[0].columns.len(), diagram::ROWS_COLLAPSED);
        d.cards[0].more.unwrap()
    };
    let p = h.state().model_view.screen_pos(more.center());
    click(&mut h, p);
    h.step();
    let d = h.state().model_view.diagram().unwrap();
    assert_eq!(d.cards[0].columns.len(), 31);
    assert!(h.state().model_view.expanded.contains("Wide"));
}

/// An open error names its file once: a message that already has the path is not prefixed again.
#[test]
fn open_errors_name_the_file_once() {
    let p = "C:/data/shop.pbix";
    assert_eq!(
        crate::app::with_path(p, "cannot read"),
        "C:/data/shop.pbix: cannot read"
    );
    assert_eq!(
        crate::app::with_path(p, "C:/data/shop.pbix: not a ZIP file"),
        "C:/data/shop.pbix: not a ZIP file"
    );
    assert_eq!(
        crate::app::with_path(p, "cannot read C:/data/shop.pbix/Report: denied"),
        "cannot read C:/data/shop.pbix/Report: denied"
    );
}

/// The label of the open form's button, its verb (`form_labels`).
fn form_verb(h: &Harness<'_, App>) -> &'static str {
    let id = h.state().form.as_ref().map_or("", |f| f.id);
    let c = crate::registry::find(id).unwrap();
    crate::form_labels::verb(c, crate::i18n::Lang::En)
}

mod aggs_ui_tests;
mod analytics_ui_tests;
mod analyze_ui_tests;
mod answer_ui_tests;
mod backstage_tests;
mod bookmarks_ui_tests;
mod bulk_ui_tests;
mod buttons_ui_tests;
mod canvas_desktop_tests;
mod canvas_ui_tests;
mod contrast_ui_tests;
mod control_ui_tests;
mod custom_visuals_ui_tests;
mod data_age_ui_tests;
mod data_tip_ui_tests;
mod data_view_tests;
mod date_table_ui_tests;
mod dax_query_ui_tests;
mod day_speed_ui_tests;
mod day_ui_tests;
mod decomp_ui_tests;
mod dialog_footer_ui_tests;
mod dialog_keys_ui_tests;
mod dialog_tests;
mod drill_ui_tests;
mod embed_tokens_ui_tests;
mod empty_state_ui_tests;
mod engine_words_ui_tests;
mod every_surface_ui_tests;
mod export_tests;
mod fields_dialog_ui_tests;
mod file_access_ui_tests;
mod filled_surface_ui_tests;
mod filter_order_ui_tests;
mod filter_pane_format_ui_tests;
mod filters_ui_tests;
mod first_click_ui_tests;
mod first_hour_ui_tests;
mod first_report_ui_tests;
mod focus_table_ui_tests;
mod focus_ui_tests;
mod format_ui_tests;
mod formula_ui_tests;
mod frame_cost_tests;
mod gantt_ui_tests;
mod get_data_azure_ui_tests;
mod get_data_cloud_ui_tests;
mod get_data_connectors_ui_tests;
mod get_data_new_ui_tests;
mod get_data_other_ui_tests;
mod get_data_service_ui_tests;
mod get_data_storage_ui_tests;
mod get_data_ui_tests;
pub(crate) mod greyed;
mod group_ui_tests;
mod guide_pictures_ui_tests;
mod heat_grid_ui_tests;
mod icon_gallery_ui_tests;
mod identity_ui_tests;
mod import_notes_ui_tests;
mod interactions_ui_tests;
mod kept_page_ui_tests;
mod keyboard_tasks_ui_tests;
mod keyboard_ui_tests;
mod label_ui_tests;
mod language_ui_tests;
mod last_state_ui_tests;
mod lineage_ui_tests;
mod logo_ui_tests;
mod long_text_ui_tests;
mod macros_ui_tests;
mod map_moves_ui_tests;
mod maps_ui_tests;
mod mark_date_ui_tests;
mod matrix_ui_tests;
mod mobile_ui_tests;
mod model_explorer_ui_tests;
mod model_sec_ui_tests;
pub(crate) mod named;
mod navigator_ui_tests;
mod optimize_ui_tests;
mod options_dialog_ui_tests;
mod outline_ui_tests;
mod overflow_ui_tests;
mod own_visuals_ui_tests;
mod owner_choices_ui_tests;
mod palette_ui_tests;
mod pane_room_ui_tests;
mod panes_ui_tests;
mod param_edit_ui_tests;
mod param_ui_tests;
mod perf_ui_tests;
mod phone_filters_ui_tests;
mod phone_home_ui_tests;
mod phone_ui_tests;
mod phone_visual_ui_tests;
mod play_ui_tests;
mod pq_columns_ui_tests;
mod pq_editor_ui_tests;
mod pq_folding_ui_tests;
mod pq_header_menu_ui_tests;
mod pq_live_ui_tests;
mod pq_speed_tests;
mod pq_tabs_ui_tests;
mod privacy_options_ui_tests;
mod problems_ui_tests;
mod quick_ui_tests;
mod readable_ui_tests;
mod reader_filters_ui_tests;
mod reading_ui_tests;
mod recovery_tests;
mod refresh_policy_ui_tests;
mod refresh_ui_tests;
mod relationships_ui_tests;
mod report_settings_ui_tests;
mod resize_ui_tests;
mod ribbon_tests;
mod rich_ui_tests;
mod roles_ui_tests;
mod screen_reader_ui_tests;
mod scroll_moves_ui_tests;
mod selection_ui_tests;
mod share_item_ui_tests;
mod sharepoint_ui_tests;
mod sign_out_ui_tests;
mod signin_ui_tests;
mod slicer_items_ui_tests;
mod slicer_levels_ui_tests;
mod slicer_scroll_ui_tests;
mod speed_scroll;
mod speed_ui_tests;
mod spoken_ui_tests;
mod stop_ui_tests;
mod storage_ui_tests;
mod sync_ui_tests;
mod table_labels_ui_tests;
mod template_gallery_ui_tests;
mod text_box_ui_tests;
mod themes_ui_tests;
mod tmdl_view_ui_tests;
mod translations_ui_tests;
mod tree_move_ui_tests;
mod value_icons_ui_tests;
mod value_styles_ui_tests;
mod view_as_ui_tests;
mod view_rail_ui_tests;
mod viewer_ui_tests;
mod viscalc_ui_tests;
mod visual_rows_ui_tests;
mod visual_scroll_ui_tests;
mod window_words_ui_tests;
mod zones_ui_tests;
