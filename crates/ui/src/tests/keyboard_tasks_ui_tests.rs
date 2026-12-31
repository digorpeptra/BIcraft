//! A report made with the keyboard alone (docs/dev/interface.md, "Moving the focus"), task by task: open a file,
//! load a CSV file, add a visual and its fields, move, size and
//! sort it, write its title, a measure, a filter, change page, use the panes, run a command by the
//! palette, undo, save. Key presses only, never a pointer; after each one the focus is on a control
//! of the window, in sight, with its ring ([`Keys::press`]).
//! Role: check keyboard tasks (ui)

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, opening_shell, steps};
use super::harness;
use crate::App;
use crate::keyboard;
use crate::shell::Caps;

const CTRL_SHIFT: Modifiers = Modifiers {
    ctrl: true,
    shift: true,
    ..Modifiers::NONE
};

/// The window, used by its keys alone.
struct Keys {
    h: Harness<'static, App>,
    /// What had the focus after each key (a failure prints the last ones).
    trail: RefCell<Vec<String>>,
}

impl Keys {
    fn new(app: App) -> Keys {
        let mut h = harness(app, (1400.0, 900.0));
        steps(&mut h, 6);
        Keys {
            h,
            trail: RefCell::default(),
        }
    }

    fn send(&mut self, key: Key, mut modifiers: Modifiers) {
        // Windows and Linux give Ctrl as both
        modifiers.command = modifiers.ctrl;
        for pressed in [true, false] {
            let e = Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            self.h.event_modifiers(e, modifiers);
        }
        steps(&mut self.h, 7);
    }

    /// Presses a key; the focus is then somewhere, drawn, in the window and with its ring.
    #[track_caller]
    fn press(&mut self, key: Key, modifiers: Modifiers) {
        self.send(key, modifiers);
        let what = format!("{modifiers:?} {key:?} -> {}", self.on());
        self.trail.borrow_mut().push(what);
        let r = self.focused().unwrap_or_else(|| self.lost("no focus"));
        let window = self.h.ctx.content_rect();
        if !(window.contains(r.center()) && r.is_positive()) {
            self.lost(&format!("the focus is out of sight at {r:?}"));
        }
        if !self.h.state().keyboard.keyboard {
            self.lost("the focus has no ring");
        }
    }

    #[track_caller]
    fn key(&mut self, key: Key) {
        self.press(key, Modifiers::NONE);
    }

    #[track_caller]
    fn lost(&self, why: &str) -> ! {
        let t = self.trail.borrow();
        let last = t.get(t.len().saturating_sub(30)..).unwrap_or_default();
        panic!("{why}; the last keys:\n{}", last.join("\n"));
    }

    fn write(&mut self, text: &str) {
        self.h.event(Event::Text(text.to_string()));
        steps(&mut self.h, 4);
    }

    /// The focused control's rectangle in sight.
    fn focused(&self) -> Option<Rect> {
        keyboard::focused(&self.h.ctx).map(|(_, r)| r)
    }

    /// The focused control's accessible name.
    fn on(&self) -> String {
        self.h
            .root()
            .children_recursive()
            .find(|n| n.accesskit_node().is_focused())
            .and_then(|n| n.accesskit_node().label())
            .unwrap_or_default()
    }

    fn role(&self) -> Option<Role> {
        self.h
            .root()
            .children_recursive()
            .find(|n| n.accesskit_node().is_focused())
            .map(|n| n.accesskit_node().role())
    }

    /// What the live regions say.
    fn said(&self) -> String {
        let all: Vec<String> = self
            .h
            .root()
            .children_recursive()
            .filter(|n| n.accesskit_node().role() == Role::Status)
            .filter_map(|n| n.accesskit_node().label())
            .collect();
        all.join(" | ")
    }

    /// `key` until the control named `name` has the focus.
    #[track_caller]
    fn to(&mut self, key: Key, name: &str) {
        for _ in 0..120 {
            // a button's name may end with its keys
            if self.on() == name || self.on().starts_with(&format!("{name} (")) {
                return;
            }
            self.key(key);
        }
        self.lost(&format!("{key:?} never reaches `{name}`"));
    }

    /// Ctrl+F6 until the live region names section `name`.
    #[track_caller]
    fn section(&mut self, name: &str) {
        for _ in 0..12 {
            self.press(Key::F6, Modifiers::CTRL);
            if self.said().contains(&format!("Focus: {name}")) {
                return;
            }
        }
        self.lost(&format!("Ctrl+F6 never reaches `{name}`"));
    }

    /// Runs the command the palette finds first for `words`.
    #[track_caller]
    fn palette(&mut self, words: &str) {
        self.press(Key::P, CTRL_SHIFT);
        self.write(words);
        let first = format!("{words}, 1 of");
        assert!(
            self.said().contains(&first),
            "the palette says its first row: {}",
            self.said()
        );
        self.key(Key::Enter);
        assert!(self.h.state().palette.is_none(), "{words} ran");
    }

    fn snap(&self, at: &str) -> Value {
        let l = self.h.state().loaded.as_ref();
        l.and_then(|l| l.snap.pointer(at).cloned()).unwrap_or_default()
    }

    /// The first visual of the first page.
    fn visual(&self) -> Value {
        self.snap("/report/pages/0/visuals/0")
    }
}

/// Sales(Product, Amount), two pages, and a table of the two columns on the first.
fn shop() -> Session {
    let mut s = empty();
    let m = "#table(type table [Product = text, Amount = number], {{\"Bike\", 100}, {\"Car\", 1000}, {\"Boat\", 40}})";
    s.execute("table.import", &json!({"name": "Sales", "m": m}))
        .unwrap();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let p = json!({"page": page, "visual_type": "tableEx", "x": 20, "y": 20, "width": 400, "height": 300,
                   "fields": [{"role": "Values", "field": "Sales[Product]"},
                              {"role": "Values", "field": "Sum(Sales[Amount])"}]});
    s.execute("visual.add", &p).unwrap();
    s
}

fn empty() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Second"})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s
}

fn open(make: fn() -> Session) -> Keys {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    Keys::new(app)
}

/// The start screen of a window whose Open dialog picks the file `make` made.
fn start(dir: &crate::tempdir::TempDir, make: fn() -> Session) -> (Keys, PathBuf) {
    let path = dir.join("Shop.pbip");
    make().execute("file.save_as", &json!({"path": path})).unwrap();
    let mut shell = opening_shell();
    let p = path.clone();
    shell.pick_file = Some(Box::new(move |_, slot| {
        *slot.borrow_mut() = Some(Some(p.clone()));
    }));
    (Keys::new(App::new("en-US", shell).with_sync_render()), path)
}

#[test]
fn a_file_opens_from_the_start_screen_and_its_report_has_the_focus() {
    let dir = crate::tempdir::TempDir::new("ui-keys-open");
    // Tab alone goes from the title row to the File view and its page
    let (mut k, _) = start(&dir, empty);
    k.key(Key::Tab);
    k.to(Key::Tab, "Home");
    k.to(Key::Tab, "Open a file…");
    k.key(Key::Enter);
    assert_eq!(k.on(), "Report page: Page 1");
    assert!(k.said().contains("Focus: Report canvas"), "{}", k.said());
    // Ctrl+O, and Ctrl+F6 between the parts of the File view
    let dir = crate::tempdir::TempDir::new("ui-keys-open-2");
    let (mut k, _) = start(&dir, empty);
    k.section("File menu");
    k.section("File view");
    // from the box that searches the files, too
    k.to(Key::Tab, "Search for a file");
    k.press(Key::O, Modifiers::CTRL);
    assert_eq!(k.on(), "Report page: Page 1");
}

#[test]
fn the_file_view_takes_the_focus_and_gives_it_back() {
    let mut k = open(empty);
    k.section("Ribbon");
    k.to(Key::Tab, "File");
    k.key(Key::Enter);
    assert!(k.h.state().backstage.is_some());
    assert_eq!(k.on(), "Home", "the side menu has the focus");
    // the arrows walk the menu with egui's own focus, a page shown as it is reached
    k.key(Key::ArrowDown);
    assert_eq!(k.on(), "Open");
    let page = k.h.state().backstage.as_ref().map(|b| b.page);
    assert_eq!(page, Some(crate::backstage::Page::Open));
    k.key(Key::Escape);
    assert!(k.h.state().backstage.is_none());
    assert_eq!(k.on(), "File", "back on the tab that opened it");
}

#[test]
fn a_csv_file_loads_and_the_focus_comes_back() {
    let dir = crate::tempdir::TempDir::new("ui-keys-csv");
    let csv = dir.join("sales.csv");
    std::fs::write(&csv, "Product,Amount\nBike,100\nCar,1000\n").unwrap();
    let mut k = open(empty);
    k.section("Ribbon");
    k.to(Key::Tab, "Get data");
    k.key(Key::Enter);
    k.to(Key::Tab, "Text/CSV");
    k.key(Key::Enter);
    k.to(Key::Tab, "File path");
    k.write(&csv.display().to_string());
    // Enter connects: the dialog's next step, the Navigator, has the focus
    k.key(Key::Enter);
    k.to(Key::Tab, "Load");
    k.key(Key::Enter);
    assert!(!k.h.state().keyboard.in_dialog(), "loaded");
    assert_eq!(k.snap("/model/tables/0/name"), "sales");
    assert_eq!(k.on(), "Get data", "back on the button that opened it");
}

#[test]
fn a_visual_is_added_and_given_its_fields() {
    let mut k = open(|| {
        let mut s = shop();
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        let v = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
        s.execute("visual.remove", &json!({"page": page, "visual": v}))
            .unwrap();
        s
    });
    k.section("Visualizations pane");
    k.to(Key::Tab, "Table");
    k.key(Key::Enter);
    assert!(k.said().contains("Visual added"), "{}", k.said());
    k.section("Data pane");
    k.to(Key::Tab, "Sales");
    k.key(Key::ArrowRight);
    let expanded = |k: &Keys| {
        k.h.root()
            .children_recursive()
            .find(|n| n.accesskit_node().is_focused())
            .and_then(|n| n.accesskit_node().data().is_expanded())
    };
    assert_eq!(expanded(&k), Some(true), "a table's row says it is unrolled");
    for f in ["Product", "Amount"] {
        k.to(Key::Tab, f);
        k.key(Key::Space);
        assert_eq!(k.on(), f, "the focus stays on the field");
    }
    let fields = k.visual()["fields"].as_array().map_or(0, Vec::len);
    assert_eq!(fields, 2, "{}", k.visual());
}

/// Tab from the page to its visual.
#[track_caller]
fn to_visual(k: &mut Keys) {
    k.section("Report canvas");
    k.key(Key::Tab);
    assert_eq!(k.role(), Some(Role::Figure), "{}", k.on());
}

#[test]
fn a_visual_moves_sizes_and_sorts() {
    let mut k = open(shop);
    to_visual(&mut k);
    let figure = k.on();
    let side = |k: &Keys, s: &str| k.visual()[s].as_f64().unwrap_or_default();
    let (y, w, h) = (side(&k, "y"), side(&k, "width"), side(&k, "height"));
    k.press(Key::ArrowDown, Modifiers::SHIFT);
    assert!(side(&k, "y") > y);
    let first = k.said();
    k.press(Key::ArrowDown, Modifiers::SHIFT);
    assert_ne!(k.said(), first, "each move says where the visual is");
    k.press(Key::ArrowRight, CTRL_SHIFT);
    k.press(Key::ArrowUp, CTRL_SHIFT);
    assert!(side(&k, "width") > w, "{}", k.visual());
    assert!(side(&k, "height") < h, "{}", k.visual());
    let size = format!("size {} × {}", side(&k, "width"), side(&k, "height"));
    assert!(k.said().contains(&size), "{} says {size}", k.said());
    // never past the page nor to nothing
    for _ in 0..60 {
        k.send(Key::ArrowUp, CTRL_SHIFT);
        k.send(Key::ArrowRight, CTRL_SHIFT);
    }
    let page = k.snap("/report/pages/0/width").as_f64().unwrap_or(1280.0);
    assert!(side(&k, "height") >= f64::from(crate::canvas::MIN_SIZE));
    assert!(side(&k, "x") + side(&k, "width") <= page, "{}", k.visual());
    // the sort, in the menu of the Menu key, after which the visual has the focus again
    k.press(Key::F10, Modifiers::SHIFT);
    k.to(Key::ArrowDown, "Sort axis");
    k.key(Key::ArrowRight);
    k.to(Key::ArrowDown, "Sum of Amount");
    k.key(Key::Enter);
    assert_eq!(k.visual()["sort"][0]["field"], "Sum(Sales[Amount])");
    assert_eq!(k.on(), figure);
}

#[test]
fn a_title_is_written_and_undone_from_any_control() {
    let mut k = open(shop);
    to_visual(&mut k);
    k.section("Visualizations pane");
    k.to(Key::Tab, "Format visual");
    k.key(Key::Enter);
    k.to(Key::Tab, "General cards");
    k.key(Key::Enter);
    k.to(Key::Tab, "Title");
    k.key(Key::Enter);
    // the box, then its fx button at the right
    k.to(Key::Tab, "Title Text");
    k.write("My sales");
    k.key(Key::Enter);
    assert_eq!(k.visual()["title"], "My sales");
    assert_eq!(k.on(), "Title Text", "the box keeps the focus");
    // a row drawn from its right end is walked from its left
    k.to(Key::Tab, "Title Bold");
    k.key(Key::Tab);
    assert_eq!(k.on(), "Title Italic");
    // Ctrl+Z with the focus on a button
    k.press(Key::Z, Modifiers::CTRL);
    assert_eq!(k.visual()["title"], Value::Null, "{}", k.said());
    assert!(k.said().contains("Undone"), "{}", k.said());
}

#[test]
fn a_measure_is_written_with_completion_from_the_palette() {
    let mut k = open(shop);
    to_visual(&mut k);
    let before = k.on();
    k.palette("New measure");
    assert_eq!(k.on(), "Formula", "the bar takes the focus the palette leaves");
    assert!(k.said().contains("Ctrl+F6 leaves"), "{}", k.said());
    k.write("SU");
    let first = k.said();
    assert!(first.contains("function, 1 of"), "the list says its row: {first}");
    k.key(Key::ArrowDown);
    assert!(k.said().contains(", 2 of"), "{}", k.said());
    k.write("M");
    k.key(Key::Tab);
    k.write("Sales[Amount])");
    if k.h.state().formula.completion.is_some() {
        k.key(Key::Escape);
    }
    k.key(Key::Enter);
    let m = k.snap("/model/tables/0/measures/0/expression");
    assert_eq!(m, "SUM(Sales[Amount])", "{}", k.h.state().formula.text);
    assert_eq!(k.on(), before, "back where the measure was asked for");
}

#[test]
fn a_filter_is_set_in_its_pane() {
    let mut k = open(shop);
    to_visual(&mut k);
    k.section("Filters pane");
    k.to(Key::Tab, "Product is (All)");
    k.key(Key::Enter);
    k.to(Key::Tab, "Bike");
    k.key(Key::Space);
    assert_eq!(k.on(), "Bike", "the focus stays on the value");
    let first = k.visual()["filters"][0].clone();
    assert_eq!(first["field"], "Sales[Product]", "{first}");
    // another kind of filter: Enter chooses in the list, closes it and leaves the focus on its box
    k.to(Key::Tab, "Filter type of Product");
    k.key(Key::Enter);
    assert!(egui::Popup::is_any_open(&k.h.ctx));
    k.to(Key::ArrowDown, "Advanced filtering");
    k.key(Key::Enter);
    assert!(!egui::Popup::is_any_open(&k.h.ctx), "the list is closed");
    assert_eq!(k.on(), "Filter type of Product");
    k.to(Key::Tab, "Value 1 Product");
    k.write("Car");
    k.to(Key::Tab, "Apply filter on Product");
    k.key(Key::Enter);
    let f = k.visual()["filters"][0].clone();
    assert_eq!(f["type"], "advanced", "{f}");
    assert!(k.said().contains("Filter applied"), "{}", k.said());
}

#[test]
fn the_pages_change_and_the_arrows_stay_on_their_tabs() {
    let mut k = open(shop);
    k.section("Page tabs");
    k.to(Key::ArrowRight, "Second");
    k.key(Key::Enter);
    assert_eq!(k.h.state().active_page(), 1);
    assert_eq!(k.on(), "Second");
    for _ in 0..4 {
        k.key(Key::ArrowRight);
    }
    assert_eq!(k.on(), "Add a page", "the last of the row");
}

#[test]
fn every_pane_opens_and_closes_with_the_focus() {
    let mut k = open(shop);
    k.section("Data pane");
    for pane in ["Selection", "Bookmarks", "Sync slicers"] {
        // a pane closed in turn leaves the focus on its icon, the others beside it
        k.section("Closed panes");
        k.to(Key::Tab, &format!("Open the {pane} pane"));
        k.key(Key::Enter);
        assert!(
            k.said().contains(&format!("Focus: {pane} pane")),
            "{pane}: {} {}",
            k.on(),
            k.said()
        );
        k.to(Key::Tab, &format!("Collapse the {pane} pane"));
        k.key(Key::Enter);
        assert_eq!(k.on(), format!("Open the {pane} pane"));
    }
}

#[test]
fn a_pane_closes_opens_and_is_resized() {
    let mut k = open(shop);
    k.section("Data pane");
    let w = k.h.state().prefs.panes.data_width;
    k.press(Key::Tab, Modifiers::SHIFT);
    assert_eq!(k.on(), "Resize panel");
    k.key(Key::ArrowLeft);
    assert!(k.h.state().prefs.panes.data_width > w);
    k.key(Key::ArrowRight);
    k.key(Key::ArrowRight);
    assert!(k.h.state().prefs.panes.data_width < w);
    // the handle between two panes is that of the one at its right
    let build = k.h.state().prefs.panes.build_width;
    k.section("Visualizations pane");
    k.press(Key::Tab, Modifiers::SHIFT);
    k.key(Key::ArrowRight);
    assert!(k.h.state().prefs.panes.build_width < build);
    k.section("Data pane");
    k.to(Key::Tab, "Collapse the Data pane");
    k.key(Key::Enter);
    assert!(!k.h.state().prefs.panes.data, "closed");
    assert_eq!(k.on(), "Open the Data pane", "its icon has the focus");
    k.key(Key::Enter);
    assert!(k.h.state().prefs.panes.data, "open again");
    assert_eq!(k.on(), "Collapse the Data pane", "the pane has it again");
}

#[test]
fn the_file_is_saved_from_a_text_box() {
    let dir = crate::tempdir::TempDir::new("ui-keys-save");
    let (mut k, path) = start(&dir, shop);
    k.press(Key::O, Modifiers::CTRL);
    k.palette("New page");
    k.section("Data pane");
    k.to(Key::Tab, "Search the fields");
    k.press(Key::S, Modifiers::CTRL);
    assert!(k.said().contains("Saved"), "{}", k.said());
    assert_eq!(k.on(), "Search the fields");
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": path})).unwrap();
    assert_eq!(s.report.map(|r| r.pages.len()), Some(3));
}

/// A chord pressed and released between two frames, as a slow window gets it: Ctrl is up again when
/// the frame reads the keys.
#[test]
fn a_quick_press_of_a_chord_is_not_lost() {
    let mut k = open(shop);
    let quick = |k: &mut Keys, key: Key, mut m: Modifiers| {
        m.command = m.ctrl;
        for (pressed, modifiers) in [(true, m), (false, Modifiers::NONE)] {
            k.h.input_mut().events.extend([
                Event::ModifiersChanged(modifiers),
                Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                },
            ]);
        }
        steps(&mut k.h, 4);
    };
    quick(&mut k, Key::S, Modifiers::CTRL);
    assert!(k.h.state().backstage.is_some(), "Ctrl+S asks for a name");
    quick(&mut k, Key::P, CTRL_SHIFT);
    assert!(k.h.state().palette.is_some(), "Ctrl+Shift+P");
}

/// Undo is greyed once there is nothing left to undo: egui takes the focus from a greyed control.
#[test]
fn a_button_that_greys_itself_gives_the_focus_to_its_neighbour() {
    let mut k = open(empty);
    // the palette's key, the focus nowhere yet: the report has it once the command ran
    k.palette("New page");
    assert!(k.on().starts_with("Report page: "), "{}", k.on());
    k.section("Ribbon");
    k.to(Key::Tab, "Undo");
    for _ in 0..12 {
        if k.on().starts_with("Undo (") {
            k.key(Key::Enter);
        }
    }
    let n = k.snap("/report/pages").as_array().map_or(0, Vec::len);
    assert!(n < 3, "undone");
    assert!(!k.on().starts_with("Undo ("), "{}", k.on());
}

/// G84: what a drag from a well to another does.
#[test]
fn a_field_goes_to_another_well_from_its_menu() {
    let mut k = open(|| {
        let mut s = shop();
        let page = s.report.as_ref().unwrap().pages[0].clone();
        let old = json!({"page": page.name, "visual": page.visuals[0].name});
        s.execute("visual.remove", &old).unwrap();
        let p = json!({"page": page.name, "visual_type": "clusteredColumnChart", "x": 20, "y": 20,
                       "width": 400, "height": 300,
                       "fields": [{"role": "Category", "field": "Sales[Product]"},
                                  {"role": "Y", "field": "Sum(Sales[Amount])"}]});
        s.execute("visual.add", &p).unwrap();
        s
    });
    to_visual(&mut k);
    k.section("Visualizations pane");
    k.to(Key::Tab, "Product in X-axis");
    k.press(Key::F10, Modifiers::SHIFT);
    k.to(Key::ArrowDown, "Move to");
    k.key(Key::Enter);
    k.to(Key::ArrowDown, "Legend");
    k.key(Key::Enter);
    let fields = k.visual()["fields"].clone();
    let roles: Vec<&str> = fields
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["role"].as_str())
        .collect();
    assert!(
        roles.contains(&"Series") && !roles.contains(&"Category"),
        "{fields}"
    );
}

/// G84: a card of the model's diagram is reached, moved, and its menu opened.
#[test]
fn a_card_of_the_diagram_moves_by_the_arrows() {
    let mut k = open(|| {
        let mut s = shop();
        let m = "#table(type table [Product = text, Kind = text], {{\"Bike\", \"Land\"}})";
        s.execute("table.import", &json!({"name": "Kinds", "m": m}))
            .unwrap();
        s
    });
    k.section("Views");
    k.to(Key::Tab, "Model view");
    k.key(Key::Enter);
    k.section("View");
    k.to(Key::Tab, "Kinds");
    assert_eq!(k.role(), Some(Role::Figure));
    let at = |k: &Keys| {
        let all = k.h.root().children_recursive();
        let card = all.filter(|n| n.accesskit_node().role() == Role::Figure);
        let mut card = card.filter(|n| n.accesskit_node().label().as_deref() == Some("Kinds"));
        card.next().unwrap().rect().min
    };
    let before = at(&k);
    k.key(Key::ArrowRight);
    k.key(Key::ArrowDown);
    assert_eq!(k.on(), "Kinds", "the focus stays on the card");
    let after = at(&k);
    assert!(after.x > before.x && after.y > before.y, "{before:?} {after:?}");
    let saved = k.snap("/model/diagram");
    assert!(saved.to_string().contains("Kinds"), "{saved}");
    k.press(Key::F10, Modifiers::SHIFT);
    assert!(egui::Popup::is_any_open(&k.h.ctx), "the menu of the table");
    k.key(Key::Escape);
    assert_eq!(k.on(), "Kinds");
}

/// G84: the steps of a query, walked, shown and moved in the Power Query editor.
#[test]
fn the_steps_of_a_query_are_shown_and_moved() {
    let mut k = open(|| {
        let mut s = empty();
        let m = "let Source = #table(type table [Product = text, Amount = number], {{\"Bike\", 100}, {\"Car\", 5}}), \
                 Sorted = Table.Sort(Source, {{\"Amount\", Order.Ascending}}), \
                 Kept = Table.SelectRows(Sorted, each [Amount] > 1) in Kept";
        s.execute("table.import", &json!({"name": "Sales", "m": m}))
            .unwrap();
        s
    });
    k.palette("Transform data");
    let steps_of = |k: &Keys| -> Vec<String> {
        let e = k.h.state().cmd.pq.as_ref();
        let e = e.unwrap_or_else(|| k.lost("the editor is not open"));
        let q = e.selected.and_then(|i| e.queries.get(i));
        let rows = q.and_then(|q| q.steps.clone()).unwrap_or_default();
        rows.into_iter().map(|r| r.name).collect()
    };
    for _ in 0..200 {
        if !steps_of(&k).is_empty() {
            break;
        }
        steps(&mut k.h, 2);
    }
    assert_eq!(steps_of(&k), ["Source", "Sorted", "Kept"]);
    k.to(Key::Tab, "Sorted");
    k.key(Key::Enter);
    let shown = k.h.state().cmd.pq.as_ref().and_then(|e| e.step.clone());
    assert_eq!(shown.as_deref(), Some("Sorted"));
    k.press(Key::F10, Modifiers::SHIFT);
    k.to(Key::ArrowDown, "Move down");
    k.key(Key::Enter);
    for _ in 0..200 {
        if steps_of(&k) == ["Source", "Kept", "Sorted"] {
            break;
        }
        steps(&mut k.h, 2);
    }
    assert_eq!(steps_of(&k), ["Source", "Kept", "Sorted"]);
}
