//! Every surface of the app looked at (docs/dev/interface.md, "What a change of the UI must respect", "Every
//! surface"): the window each command
//! of the registry opens and its form, the dialogs of [`super::dialog_footer_ui_tests::dialogs`],
//! the views, the panes, the File view, the Options pages, the ribbon's tabs and their menus and
//! drop-downs, at the smallest window, in a large one and on a screen at 150 %, in the three themes
//! and the languages the app offers. In each: no text cut or drawn over another, no control outside its window, the
//! contrast of texts and controls, a name for each control (the `Named` plugin of the test
//! windows), Escape closes it, and what scrolls scrolls from the keyboard.
//!
//! A new command, ribbon menu, view, File page or Options page is looked at by itself. The gate
//! looks at each surface once per language or theme, spread over the pairs; the nightly run
//! (`cargo xtask heavy`) at every one of them.
//! Role: check dialog and pane (ui)

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use egui::{Event, Id, Key, LayerId, Modifiers, Order, Rect, Role, Shape};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;
use serde_json::json;

use super::backstage_tests::steps;
use super::contrast_ui_tests::{THEMES, flat, low};
use super::dialog_footer_ui_tests::{dialogs, reset, select_chart, shop};
use super::shop_snapshot;
use crate::App;
use crate::app::Tab;
use crate::i18n::Lang;
use crate::registry::{self, Tab as RTab};
use crate::source::Loaded;
use crate::theme::Brightness;

/// A window: its size in points and its pixels per point.
type Size = (f32, f32, f32);

/// The smallest window (`with_min_inner_size` of the desktop's `main.rs`), a large one, and a full
/// HD screen at 150 %, whose letters fall on other pixels.
const SMALL: Size = (640.0, 420.0, 1.0);
const LARGE: Size = (1920.0, 1080.0, 1.0);
const SCALED: Size = (1280.0, 720.0, 1.5);

/// The report's and the model's own names, which a narrow list may cut.
const OWN: [&str; 14] = [
    "Sales",
    "Category",
    "Amount",
    "Total",
    "Broken",
    "Shop",
    "shop",
    "Page 1",
    "Wheels",
    "Toys",
    "Games",
    "Parameter ",
    "Table ",
    "p",
];

/// What is known and stays: the surface, what its finding starts with, and why.
const KNOWN: [(&str, &str, &str); 1] = [(
    "Selection pane",
    "cut with an ellipsis",
    "the rows are the names of the visuals, as long as their author made them: whole in their tip",
)];

type Show = dyn Fn(&mut Harness<'_, App>) + Send + Sync;

/// A place of the app, and how to show it from the Report view with nothing open.
struct Surface {
    name: String,
    show: Box<Show>,
    /// It is a window or a menu: Escape closes it.
    closes: bool,
}

fn surface(
    name: impl Into<String>,
    closes: bool,
    show: impl Fn(&mut Harness<'_, App>) + Send + Sync + 'static,
) -> Surface {
    Surface {
        name: name.into(),
        show: Box::new(show),
        closes,
    }
}

fn press(h: &mut Harness<'_, App>, key: Key) {
    for pressed in [true, false] {
        h.event_modifiers(
            Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
            Modifiers::NONE,
        );
    }
    steps(h, 3);
}

/// The layers over the window with something in them: dialogs, menus.
fn over(h: &Harness<'_, App>) -> Vec<LayerId> {
    h.ctx.viewport(|v| {
        v.prev_pass
            .widgets
            .layers()
            .filter(|(l, w)| matches!(l.order, Order::Middle | Order::Foreground) && !w.is_empty())
            .map(|(l, _)| *l)
            .collect()
    })
}

/// The controls of the wanted roles, by the value of their widget's id.
fn ids(h: &Harness<'_, App>, wanted: impl Fn(Role) -> bool) -> HashMap<u64, (Role, String)> {
    h.root()
        .children_recursive()
        .map(|n| n.accesskit_node())
        .filter(|a| wanted(a.role()))
        .map(|a| (a.locate().0.0, (a.role(), a.label().unwrap_or_default())))
        .collect()
}

/// The name of the topmost dialog.
fn title(h: &Harness<'_, App>) -> Option<String> {
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Window && n.accesskit_node().parent().is_some())
        .last()
        .map(|n| n.accesskit_node().label().unwrap_or_default())
}

fn restore(h: &mut Harness<'_, App>, loaded: &Loaded) {
    egui::Popup::close_all(&h.ctx);
    let app = h.state_mut();
    let theme = app.prefs.theme;
    app.prefs = crate::prefs::Prefs {
        theme,
        ..Default::default()
    };
    app.palette = None;
    app.error = None;
    app.popup = None;
    app.status.clear();
    app.ribbon_tab = RTab::Home;
    app.panes = Default::default();
    app.formula = Default::default();
    app.model_view.sel = None;
    reset(h, loaded);
}

/// The views, the panes, the File view, the Options pages and the ribbon's tabs.
fn places() -> Vec<Surface> {
    let mut out = vec![surface("Report view", false, |_| {})];
    for tab in [Tab::Data, Tab::Model, Tab::Query, Tab::Tmdl] {
        out.push(surface(format!("{tab:?} view"), false, move |h| {
            h.state_mut().show_tab(tab);
        }));
    }
    for tab in [
        crate::format_pane::Tab::Build,
        crate::format_pane::Tab::Format,
        crate::format_pane::Tab::Analytics,
    ] {
        out.push(surface(format!("{tab:?} tab"), false, move |h| {
            select_chart(h.state_mut());
            h.state_mut().panes.format.tab = tab;
        }));
    }
    type Open = fn(&mut App);
    let panes: [(&str, Open); 4] = [
        ("Selection pane", |a| a.prefs.panes.selection = true),
        ("Bookmarks pane", |a| a.prefs.panes.bookmarks = true),
        ("Sync slicers pane", |a| a.prefs.panes.sync = true),
        ("Problems pane", |a| {
            crate::panes::open_pane(a, crate::panes::Pane::Problems)
        }),
    ];
    for (name, open) in panes {
        out.push(surface(name, false, move |h| open(h.state_mut())));
    }
    for page in file_pages() {
        out.push(surface(format!("File, {page:?}"), true, move |h| {
            h.state_mut().backstage = Some(crate::backstage::Backstage::new(page));
        }));
    }
    for task in crate::backstage::Task::ALL {
        out.push(surface(format!("File, Export, {task:?}"), true, move |h| {
            let mut bs = crate::backstage::Backstage::new(crate::backstage::Page::Export);
            bs.task = task;
            h.state_mut().backstage = Some(bs);
        }));
    }
    for page in crate::options_dialog::Page::ALL {
        out.push(surface(format!("Options, {page:?}"), true, move |h| {
            crate::options_dialog::open(h.state_mut(), page);
        }));
    }
    for tab in RTab::ALL.into_iter().filter(|t| *t != RTab::File) {
        out.push(surface(format!("{tab:?} ribbon"), false, move |h| ribbon(h, tab)));
    }
    out.push(surface("Command palette", true, |h| {
        crate::palette::toggle(h.state_mut());
    }));
    out
}

/// The pages of the File view: a new one does not compile until it is listed.
fn file_pages() -> Vec<crate::backstage::Page> {
    use crate::backstage::Page;
    let all = vec![Page::Home, Page::Open, Page::Info, Page::Export, Page::Options];
    for p in &all {
        match p {
            Page::Home | Page::Open | Page::Info | Page::Export | Page::Options => {}
        }
    }
    all
}

/// Shows ribbon tab `tab` with the selection it needs.
fn ribbon(h: &mut Harness<'_, App>, tab: RTab) {
    match tab {
        RTab::Format | RTab::Visual => {
            select_chart(h.state_mut());
        }
        RTab::Table => {
            h.state_mut().show_tab(Tab::Model);
            h.state_mut().model_view.sel = Some(crate::model_view::Sel::Table("Sales".into()));
        }
        RTab::Measure => {
            h.state_mut().show_tab(Tab::Model);
            h.state_mut().model_view.sel = Some(crate::model_view::Sel::Measure {
                table: "Sales".into(),
                name: "Total".into(),
            });
        }
        _ => {}
    }
    steps(h, 2);
    h.state_mut().ribbon_tab = tab;
}

/// Presses the `at`th control of the window in the order of the accessibility tree.
fn push(h: &mut Harness<'_, App>, at: usize) {
    if let Some(n) = h.root().children_recursive().nth(at) {
        n.click_accesskit();
    }
    steps(h, 3);
}

/// Where the menus and drop-downs of `s` are: the place of each control that opens one, found by
/// pressing them in the English window.
fn menus(h: &mut Harness<'_, App>, s: &Surface, loaded: &Loaded) -> Vec<(usize, String)> {
    let show = |h: &mut Harness<'_, App>| {
        restore(h, loaded);
        (s.show)(h);
        steps(h, 5);
    };
    show(h);
    let l = h.state().lang;
    let named: BTreeSet<&str> = crate::ribbon_layout::groups(h.state().ribbon_tab)
        .iter()
        .flat_map(|g| g.items)
        .filter_map(|i| match i {
            crate::ribbon_layout::Item::Menu(m) => Some(m.text(l)),
            _ => None,
        })
        .collect();
    let mut out = Vec::new();
    for (i, n) in h.root().children_recursive().enumerate() {
        let a = n.accesskit_node();
        let name = a.label().unwrap_or_default();
        let opens = a.role() == Role::ComboBox
            || (a.role() == Role::Button && (named.contains(name.as_str()) || name.ends_with(" options")));
        if opens && !a.is_disabled() {
            out.push((i, name));
        }
    }
    let mut kept = Vec::new();
    for (i, name) in out {
        push(h, i);
        if egui::Popup::is_any_open(&h.ctx) {
            kept.push((i, name));
            egui::Popup::close_all(&h.ctx);
            steps(h, 1);
        } else {
            show(h);
        }
    }
    kept
}

/// What is wrong in one frame: kind and what, and where.
type Found = BTreeMap<String, String>;

fn letters(s: &str) -> bool {
    s.chars().any(char::is_alphanumeric)
}

fn short(s: &str) -> String {
    s.chars().take(60).collect::<String>().replace('\n', "⏎")
}

/// The rows whose arrows, and the focus, scroll them in place of a bar: a ribbon wider than the
/// window.
fn arrows(h: &Harness<'_, App>) -> Vec<Rect> {
    let l = h.state().lang;
    let names = [
        l.t("Scroll the ribbon left", "Faire défiler le ruban vers la gauche"),
        l.t("Scroll the ribbon right", "Faire défiler le ruban vers la droite"),
    ];
    h.root()
        .children_recursive()
        .filter(|n| {
            n.accesskit_node()
                .label()
                .is_some_and(|x| names.contains(&x.as_str()))
        })
        .map(|n| n.rect().expand2(egui::vec2(f32::INFINITY, 40.0)))
        .collect()
}

/// The texts of the last frame that are cut or drawn over another.
fn texts(h: &Harness<'_, App>) -> BTreeSet<String> {
    let page = h.state().placed.map(|p| p.rect);
    let shapes = flat(h);
    let strips = arrows(h);
    let mut bars = Vec::new();
    let mut fields = Vec::new();
    for n in h.root().children_recursive() {
        let a = n.accesskit_node();
        if a.raw_bounds().is_none() {
            continue;
        }
        match a.role() {
            Role::ScrollBar => bars.push(n.rect()),
            Role::TextInput | Role::MultilineTextInput if a.value().is_some_and(|v| !v.is_empty()) => {
                fields.push(n.rect());
            }
            _ => {}
        }
    }
    let covered = |i: usize, r: Rect| {
        shapes.iter().skip(i + 1).any(|(clip, s)| {
            matches!(s, Shape::Rect(x) if x.fill.a() == 255 && x.rect.contains(r.center()))
                && clip.contains(r.center())
        })
    };
    let mut out = BTreeSet::new();
    // a window or a menu painted between two texts hides the first where the second is
    let between = |from: usize, to: usize, r: Rect| {
        shapes.iter().take(to).skip(from + 1).any(|(clip, s)| {
            matches!(s, Shape::Rect(x) if x.fill.a() == 255 && x.rect.contains(r.center()))
                && clip.contains(r.center())
        })
    };
    let mut seen: Vec<(usize, Rect, &str)> = Vec::new();
    for (i, (clip, s)) in shapes.iter().enumerate() {
        let Shape::Text(t) = s else { continue };
        let text = t.galley.text();
        if t.angle != 0.0 || !letters(text) {
            continue;
        }
        let r = t.visual_bounding_rect();
        let shown = r.intersect(*clip);
        if !r.is_positive()
            || !shown.is_positive()
            || page.is_some_and(|p| p.contains(r.center()) && h.state().tab == Tab::Report)
            || covered(i, shown)
        {
            continue;
        }
        let own = OWN.iter().any(|o| text.contains(o));
        let in_field = fields.iter().any(|f| f.expand(2.0).contains_rect(shown));
        let across = strips.iter().any(|s| s.y_range().contains(shown.center().y))
            || bars.iter().any(|b| {
                b.width() > b.height()
                    && b.x_range().contains(shown.center().x)
                    && b.bottom() + 2.0 >= shown.top()
            });
        let down = bars
            .iter()
            .any(|b| b.height() > b.width() && b.y_range().contains(shown.center().y));
        // the message of the status bar ends where its buttons start: whole in its tip and to a
        // screen reader
        let status = shown.top() > h.ctx.content_rect().bottom() - crate::app::STATUS_H;
        if t.galley.elided && !own && !status {
            out.insert(format!("cut with an ellipsis: {:?}", short(text)));
        }
        if !in_field && !across && (r.left() < clip.left() - 1.5 || r.right() > clip.right() + 1.5) {
            out.insert(format!("cut at the side: {:?}", short(text)));
        }
        if !in_field && !down && shown.height() < r.height() - 3.0 {
            out.insert(format!("cut in height: {:?}", short(text)));
        }
        // by its lines: a text that wraps may start at the end of another's line
        let lines: Vec<Rect> = t
            .galley
            .rows
            .iter()
            .filter(|l| l.glyphs.iter().any(|g| !g.chr.is_whitespace()))
            .map(|l| {
                l.rect_without_leading_space()
                    .translate(t.pos.to_vec2())
                    .intersect(*clip)
            })
            .collect();
        for (at, o, other) in &seen {
            let hit = lines.iter().map(|l| o.intersect(*l));
            if hit
                .into_iter()
                .any(|x| x.width() > 2.0 && x.height() > 3.0 && !between(*at, i, x))
            {
                out.insert(format!("over another: {:?} on {:?}", short(text), short(other)));
            }
        }
        if !in_field {
            seen.extend(lines.into_iter().map(|l| (i, l, text)));
        }
    }
    out
}

/// The controls cut at the side by what holds them, or that stand outside their window or menu,
/// and the windows outside the app. What a scroll area moves is not cut.
fn outside(h: &Harness<'_, App>) -> BTreeSet<String> {
    let screen = h.ctx.content_rect();
    let page = h.state().placed.map(|p| p.rect);
    let layers = over(h);
    let mut out = BTreeSet::new();
    let controls = ids(h, |role| {
        egui::accessibility::is_input(role) && !matches!(role, Role::Splitter | Role::ScrollBar)
    });
    let bars = ids(h, |role| role == Role::ScrollBar);
    let strips = arrows(h);
    h.ctx.viewport(|v| {
        for (_, all) in v.prev_pass.widgets.layers() {
            let across: Vec<Rect> = all
                .iter()
                .filter(|x| bars.contains_key(&x.id.value()) && x.rect.width() > x.rect.height())
                .map(|x| x.rect)
                .collect();
            for r in all.iter() {
                let Some((role, name)) = controls.get(&r.id.value()) else {
                    continue;
                };
                let (whole, shown) = (r.rect, r.interact_rect);
                let y = shown.center().y;
                let moved = strips.iter().any(|s| s.y_range().contains(y))
                    || across
                        .iter()
                        .any(|b| b.x_range().contains(shown.center().x) && b.bottom() + 2.0 >= shown.top());
                let canvas = page.is_some_and(|p| p.intersects(whole)) && h.state().tab == Tab::Report;
                if shown.is_positive() && shown.width() < whole.width() - 2.0 && !moved && !canvas {
                    out.insert(format!("cut at the side: {role:?} {name:?}"));
                }
            }
        }
    });
    for l in layers {
        let Some(w) = h.ctx.memory(|m| m.area_rect(l.id)) else {
            continue;
        };
        if !screen.expand(1.0).contains_rect(w) {
            out.insert(format!("window out of the app: {:?} {w:?}", l.order));
        }
        // (the edges that resize a window are on both sides of them)
        let names = ids(h, |role| {
            egui::accessibility::is_input(role) && role != Role::Splitter
        });
        h.ctx.viewport(|v| {
            for r in v.prev_pass.widgets.get_layer(l) {
                // what a scroll area has scrolled away is not outside
                let Some((role, name)) = names.get(&r.id.value()) else {
                    continue;
                };
                if r.interact_rect.is_positive() && !w.expand(1.0).contains_rect(r.interact_rect) {
                    out.insert(format!("outside its window: {role:?} {name:?}"));
                }
            }
        });
    }
    out
}

/// The dialog whose body scrolls shows its end from the keyboard: Page Down moves it, or a control
/// in it takes the focus.
fn unreachable(h: &mut Harness<'_, App>) -> Option<String> {
    let bar = |h: &Harness<'_, App>| {
        let top = over(h).last().copied()?;
        let w = h.ctx.memory(|m| m.area_rect(top.id))?;
        let bars: HashSet<u64> = ids(h, |role| role == Role::ScrollBar).into_keys().collect();
        h.ctx
            .viewport(|v| {
                let mine = v.prev_pass.widgets.get_layer(top);
                mine.filter(|x| bars.contains(&x.id.value()))
                    .map(|x| x.rect)
                    .find(|r| r.height() > r.width())
            })
            .map(|r| (w, r))
    };
    let (w, r) = bar(h)?;
    // where everything drawn in the body is
    let body = |h: &Harness<'_, App>| -> Vec<(i32, i32)> {
        flat(h)
            .iter()
            .filter(|(clip, _)| w.contains(clip.center()) && r.y_range().contains(clip.center().y))
            .map(|(_, s)| s.visual_bounding_rect())
            .filter(|b| b.is_positive() && b.right() < r.left())
            .map(|b| (b.left().round() as i32, b.top().round() as i32))
            .collect()
    };
    let before = body(h);
    press(h, Key::PageDown);
    if body(h) != before {
        return None;
    }
    let mut seen: HashSet<Id> = HashSet::new();
    for _ in 0..60 {
        press(h, Key::Tab);
        if body(h) != before {
            return None;
        }
        match h.ctx.memory(|m| m.focused()) {
            Some(id) if seen.insert(id) => {}
            _ => break,
        }
    }
    Some("its body does not scroll from the keyboard".to_string())
}

/// What to measure of a surface.
#[derive(Clone, Copy)]
struct What {
    words: bool,
    contrast: bool,
    keys: bool,
}

/// Shows `s` (and its menu at `menu`), and notes what is wrong with it.
fn look(
    h: &mut Harness<'_, App>,
    s: &Surface,
    menu: Option<&(usize, String)>,
    what: What,
    loaded: &Loaded,
) -> Found {
    restore(h, loaded);
    h.ctx.all_styles_mut(|s| s.animation_time = 0.0);
    (s.show)(h);
    steps(h, 6);
    let mut name = s.name.clone();
    if let Some((at, label)) = menu {
        push(h, *at);
        name = format!("{name} › {label}");
    }
    let mut out = Found::new();
    if what.words {
        let known = |x: &str| {
            let hit =
                |(place, start, _): &&(&str, &str, &str)| name.starts_with(place) && x.starts_with(start);
            KNOWN.iter().any(|k| hit(&k))
        };
        for x in texts(h).into_iter().chain(outside(h)).filter(|x| !known(x)) {
            out.insert(x, name.clone());
        }
    }
    if what.contrast {
        for (pair, at) in low(h) {
            out.insert(format!("contrast: {pair}"), format!("{name}: {at}"));
        }
    }
    if let Some(dir) = std::env::var_os("BICRAFT_SURFACES_DIR")
        && (!out.is_empty() || std::env::var_os("BICRAFT_SURFACES").is_some())
    {
        shoot(h, std::path::Path::new(&dir), &name);
    }
    if what.keys && (s.closes || menu.is_some()) {
        if menu.is_none()
            && let Some(x) = unreachable(h)
        {
            out.insert(format!("{name}: {x}"), String::new());
        }
        for _ in 0..4 {
            if over(h).is_empty() && h.state().backstage.is_none() {
                break;
            }
            press(h, Key::Escape);
        }
        if !over(h).is_empty() || h.state().backstage.is_some() {
            out.insert(format!("{name}: Escape does not close it"), String::new());
        }
    }
    out
}

/// What the commands of the registry open when their button is pressed with nothing chosen, each
/// window once, and the form of every command that has parameters.
fn commands(h: &mut Harness<'_, App>, loaded: &Loaded) -> Vec<Surface> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for c in registry::COMMANDS {
        restore(h, loaded);
        crate::ribbon::invoke(h.state_mut(), c.id, json!({}));
        steps(h, 4);
        if h.state().form.is_none() && !over(h).is_empty() && seen.insert(title(h).unwrap_or_default()) {
            out.push(surface(format!("{} (command)", c.id), true, move |h| {
                crate::ribbon::invoke(h.state_mut(), c.id, json!({}));
            }));
        }
        if !c.form.is_empty() {
            out.push(surface(format!("{} (form)", c.id), true, move |h| {
                crate::form::open(h.state_mut(), c.id, json!({}));
            }));
        }
    }
    out
}

/// A picture of the last frame, drawn in software: with `BICRAFT_SURFACES_DIR`, of each surface with
/// a finding, or of those `BICRAFT_SURFACES` names.
fn shoot(h: &Harness<'_, App>, dir: &std::path::Path, name: &str) {
    let out = h.output();
    let prims = h.ctx.tessellate(out.shapes.clone(), out.pixels_per_point);
    let size = h.ctx.content_rect().size() * out.pixels_per_point;
    let bg = h.ctx.global_style().visuals.panel_fill;
    let name: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    let file = format!(
        "{name}-{}-{}-{}.png",
        h.state().lang.tag(),
        h.state().prefs.theme.name(),
        size.x as u32
    );
    let image = KEPT.with_borrow(|r| {
        r.paint(
            &prims,
            out.pixels_per_point,
            [size.x as usize, size.y as usize],
            bg,
        )
    });
    std::fs::write(dir.join(file), crate::control::png(&image.unwrap()).unwrap()).unwrap();
}

thread_local! {
    /// The textures of this thread's window, kept when pictures are asked for.
    static KEPT: std::cell::RefCell<crate::offscreen::Raster> = std::cell::RefCell::default();
}

/// Keeps the textures of the test window ([`KEPT`]), or drops them when no picture is asked for. (A
/// plugin: what a test renderer must have depends on the features other crates turn on.)
pub(super) struct Kept;

impl egui::Plugin for Kept {
    fn debug_name(&self) -> &'static str {
        "textures kept for pictures"
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        if std::env::var_os("BICRAFT_SURFACES_DIR").is_some() {
            KEPT.with_borrow_mut(|r| r.apply(&mut output.textures_delta));
        } else {
            output.textures_delta.clear();
        }
    }
}

fn window(lang: Lang, theme: Brightness, size: Size, loaded: &Loaded) -> Harness<'static, App> {
    // the test window keeps its size in pixels when their density changes
    let mut h = shop(lang.tag(), loaded, (size.0 * size.2, size.1 * size.2));
    h.set_pixels_per_point(size.2);
    h.state_mut().prefs.theme = theme;
    steps(&mut h, 2);
    assert_eq!(h.state().lang, lang, "the window is in its language");
    h
}

/// Every surface, with the menus of the places, found in the English window of `size`.
fn surfaces(size: Size, loaded: &Loaded) -> Vec<(Surface, Vec<(usize, String)>)> {
    let mut h = window(Lang::En, Brightness::Light, size, loaded);
    // the title row's and the Home tab's menus are the same everywhere
    let mut seen = BTreeSet::new();
    let mut out: Vec<_> = places()
        .into_iter()
        .map(|s| {
            let mut m = if s.closes {
                Vec::new()
            } else {
                menus(&mut h, &s, loaded)
            };
            m.retain(|(_, name)| name == "More options" || seen.insert(name.clone()));
            (s, m)
        })
        .collect();
    for d in dialogs() {
        out.push((
            surface(d.name, true, move |h| (d.open)(h.state_mut())),
            Vec::new(),
        ));
    }
    out.extend(commands(&mut h, loaded).into_iter().map(|s| (s, Vec::new())));
    out
}

/// What a panic said (a control without a name, a greyed one without a reason).
fn said(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<String>()
        .cloned()
        .or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// Looks at the surfaces of `all` that `take` keeps (their place in the list), in `lang` and
/// `theme`; a panic (a control without a name) is a finding.
fn walk(
    all: &[(Surface, Vec<(usize, String)>)],
    size: Size,
    lang: Lang,
    theme: Brightness,
    what: What,
    take: impl Fn(usize) -> bool,
) -> Vec<String> {
    let loaded = shop_snapshot();
    let mut h = window(lang, theme, size, &loaded);
    let mut out = Found::new();
    // some of them, by a part of their name, to look at one again
    let only = std::env::var("BICRAFT_SURFACES").unwrap_or_default();
    let each = all
        .iter()
        .flat_map(|(s, m)| std::iter::once((s, None)).chain(m.iter().map(move |m| (s, Some(m)))));
    for (_, (s, menu)) in each
        .enumerate()
        .filter(|(n, (s, _))| take(*n) && s.name.contains(&only))
    {
        match catch_unwind(AssertUnwindSafe(|| look(&mut h, s, menu, what, &loaded))) {
            Ok(f) => {
                for (k, v) in f {
                    out.entry(k).or_insert(v);
                }
            }
            Err(e) => {
                out.insert(format!("{} {menu:?}: {}", s.name, said(&*e)), String::new());
                h = window(lang, theme, size, &loaded);
            }
        }
    }
    let at = format!(
        "{} {} {}x{} at {}",
        lang.tag(),
        theme.name(),
        size.0,
        size.1,
        size.2
    );
    out.into_iter()
        .map(|(k, v)| format!("{at}: {k}  [{v}]"))
        .collect()
}

/// What `look` finds in each language and theme, several of them at a time.
fn in_each(look: impl Fn(Lang, Brightness) -> Vec<String> + Sync) -> Vec<String> {
    let all: Vec<(Lang, Brightness)> = Lang::all()
        .into_iter()
        .flat_map(|l| THEMES.map(|t| (l, t)))
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let wrong = std::sync::Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get().min(all.len()));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(&(lang, theme)) =
                    all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let found = look(lang, theme);
                    wrong.lock().unwrap().extend(found);
                }
            });
        }
    });
    wrong.into_inner().unwrap()
}

/// Each surface in one language and one theme, every pair of them met over the surfaces. The
/// forms, all drawn by one component, are taken one in four.
fn each_once(size: Size) {
    let mut all = surfaces(size, &shop_snapshot());
    let found = all.len();
    let mut forms = 0;
    all.retain(|(s, _)| {
        let form = s.name.ends_with("(form)");
        forms += usize::from(form);
        !form || forms % 4 == 0
    });
    assert!(
        found > 400 && all.len() > 150,
        "{} of {found} surfaces",
        all.len()
    );
    let langs = Lang::all();
    let what = What {
        words: true,
        contrast: true,
        keys: true,
    };
    let wrong = in_each(|lang, theme| {
        let i = langs.iter().position(|l| *l == lang);
        let j = THEMES.iter().position(|t| *t == theme);
        let take = |n: usize| Some(n % langs.len()) == i && Some(n % THEMES.len()) == j;
        walk(&all, size, lang, theme, what, take)
    });
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn every_surface_is_readable_and_reached_in_the_smallest_window() {
    each_once(SMALL);
}

#[test]
fn every_surface_is_readable_and_reached_in_a_large_window() {
    each_once(LARGE);
}

#[test]
fn every_surface_is_readable_and_reached_at_150_percent() {
    each_once(SCALED);
}

/// The nightly run (`cargo xtask heavy`): every surface in every language and theme. The
/// colours and the keys do not depend on the language: they are looked at in English.
fn each_everywhere(size: Size) {
    // one language to look at in pictures, in the light theme
    let one = std::env::var("BICRAFT_SURFACES_LANG").ok();
    let surfaces = surfaces(size, &shop_snapshot());
    let wrong = in_each(|lang, theme| {
        if one
            .as_deref()
            .is_some_and(|o| o != lang.tag() || theme != Brightness::Light)
        {
            return Vec::new();
        }
        let what = What {
            words: true,
            contrast: lang == Lang::En,
            keys: lang == Lang::En,
        };
        walk(&surfaces, size, lang, theme, what, |_| true)
    });
    assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn every_surface_in_every_language_and_theme_in_the_smallest_window() {
    each_everywhere(SMALL);
}

#[test]
fn every_surface_in_every_language_and_theme_in_a_large_window() {
    each_everywhere(LARGE);
}

#[test]
fn every_surface_in_every_language_and_theme_at_150_percent() {
    each_everywhere(SCALED);
}

/// Two commands may have one name in a language: what the palette says after it tells them apart
/// (the `Named` plugin of the test windows fails on two buttons nothing tells apart).
#[test]
fn the_palettes_commands_are_told_apart_in_every_language() {
    let loaded = shop_snapshot();
    for lang in Lang::all() {
        let mut h = window(lang, Brightness::Light, LARGE, &loaded);
        crate::palette::toggle(h.state_mut());
        steps(&mut h, 4);
        assert!(!over(&h).is_empty(), "{}: the palette is open", lang.tag());
    }
}
