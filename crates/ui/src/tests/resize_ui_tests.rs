//! A page keeps its drawing on every frame while the one it needs is still being made: a visual resized,
//! the window, its zoom, its panes and its screen's scale changed. The page is drawn by a hand that takes a
//! counted number of frames for each drawing ([`ByHand`]), and what is looked at is what the frame paints.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};
use egui_kittest::Harness;
use serde_json::json;

use super::backstage_tests::{engine_shell, steps};
use super::canvas_ui_tests::{click_rep, find, open, screen, session, zoom};
use crate::App;
use crate::app::ViewZoom;
use crate::canvas;
use crate::offscreen::Raster;
use crate::pages::ByHand;
use crate::shell::Caps;

/// The textures of the window, for the pictures of `BICRAFT_FRAME_SHOTS=DIR`. A plugin of egui, as what a
/// renderer of the harness has to do changes with the features another crate asks of it.
#[derive(Clone, Default)]
struct Pictures(Arc<Mutex<Raster>>);

impl egui::Plugin for Pictures {
    fn debug_name(&self) -> &'static str {
        "pictures"
    }

    fn output_hook(&mut self, _: &egui::Context, output: &mut egui::FullOutput) {
        let mut textures = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        textures.apply(&mut output.textures_delta);
    }
}

/// The canvas tests' page in a window of 60 frames a second, each drawing asked for from now on taking
/// `slow` frames.
struct Window {
    h: Harness<'static, App>,
    hand: ByHand,
    slow: usize,
    /// So many drawings first come at the next frame.
    quick: usize,
    left: usize,
    textures: Pictures,
}

impl Window {
    /// `slow`: 0 for the browser, which draws between two frames.
    fn new(size: (f32, f32), slow: usize) -> Window {
        let make = || {
            let mut s = session(true);
            let page = s.report.as_ref().unwrap().pages[0].clone();
            let card = page
                .visuals
                .iter()
                .find(|v| v.visual_type.as_deref() == Some("card"));
            let place = json!({"page": page.name, "visual": card.unwrap().name, "x": 0, "y": 0, "width": 200, "height": 200});
            s.execute("visual.mobile", &place).unwrap();
            s
        };
        let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
        app.open_path(Path::new("shop.pbip"));
        let textures = Pictures::default();
        let plugin = textures.clone();
        let mut h = Harness::builder()
            .with_size(vec2(size.0, size.1))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                move |ui, app: &mut App| {
                    // (added once: egui leaves out a second one of its type)
                    ui.ctx().add_plugin(plugin.clone());
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        open(&mut h);
        steps(&mut h, 10);
        let (pages, hand) = ByHand::pages();
        h.state_mut().pages = Some(if slow == 0 { ByHand::browser() } else { pages });
        let mut w = Window {
            h,
            hand,
            slow,
            quick: 0,
            left: 0,
            textures,
        };
        w.settle();
        w
    }

    /// One frame of the window, and one of the hand that draws.
    fn frame(&mut self) {
        if self.left > 0 {
            self.left -= 1;
            if self.left == 0 {
                self.hand.finish();
            }
        }
        self.h.step();
        if self.left == 0 && self.hand.start() {
            self.left = if self.quick > 0 { 1 } else { self.slow };
            self.quick = self.quick.saturating_sub(1);
        }
    }

    /// Writes the last frame to the PNG `name` of `BICRAFT_FRAME_SHOTS`.
    fn shot(&self, name: &str) {
        let Ok(dir) = bicraft_env::var("BICRAFT_FRAME_SHOTS") else {
            return;
        };
        let out = self.h.output();
        let prims = self.h.ctx.tessellate(out.shapes.clone(), out.pixels_per_point);
        let size = self.h.ctx.content_rect().size() * out.pixels_per_point;
        let size = [size.x as usize, size.y as usize];
        let textures = self.textures.0.lock().unwrap();
        let img = textures.paint(&prims, out.pixels_per_point, size, egui::Color32::GRAY);
        let rgba = img
            .unwrap()
            .pixels()
            .iter()
            .flat_map(egui::Color32::to_array)
            .collect();
        let size = tiny_skia::IntSize::from_wh(size[0] as u32, size[1] as u32).unwrap();
        let png = tiny_skia::Pixmap::from_vec(rgba, size).unwrap().encode_png();
        std::fs::write(Path::new(&dir).join(name), png.unwrap()).unwrap();
    }

    fn settle(&mut self) {
        for _ in 0..(6 * self.slow + 20) {
            self.frame();
        }
        assert!(self.left == 0 && self.page_drawn());
    }

    /// Where the last frame puts the page's texture, in the order it is painted: rectangles of the screen.
    fn pictures(&self) -> Vec<Rect> {
        fn walk(s: &egui::Shape, id: egui::TextureId, out: &mut Vec<Rect>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, id, out)),
                egui::Shape::Mesh(m) if m.texture_id == id => out.push(m.calc_bounds()),
                _ => {}
            }
        }
        let mut out = Vec::new();
        if let Some((_, t)) = &self.h.state().texture {
            for c in &self.h.output().shapes {
                walk(&c.shape, t.id(), &mut out);
            }
        }
        out
    }

    /// Whether the last frame paints a drawing over the whole page.
    fn page_drawn(&self) -> bool {
        let page = self.h.state().placed.unwrap().rect;
        self.pictures().iter().any(|r| near(*r, page))
    }

    fn pointer(&mut self, pos: Pos2, pressed: Option<bool>) {
        let e = match pressed {
            None => Event::PointerMoved(pos),
            Some(pressed) => Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::ALT,
            },
        };
        self.h.event_modifiers(e, Modifiers::ALT);
        self.frame();
    }
}

fn near(a: Rect, b: Rect) -> bool {
    (a.min - b.min).length() < 1.6 && (a.max - b.max).length() < 1.6
}

/// The chart resized by its corner for 60 frames, then released: the frames that do not paint it at its
/// outline (of the drag, after the release), and those whose drawing is not one laid out during it. The first
/// `quick` drawings of the drag come at once, the others take `slow` frames.
fn resized(size: (f32, f32), quick: usize, slow: usize) -> [usize; 4] {
    let mut w = Window::new(size, slow);
    let (chart, r0) = find(w.h.state(), "clusteredColumnChart");
    click_rep(&mut w.h, r0.center(), Modifiers::NONE);
    w.settle();
    let z = zoom(w.h.state());
    let from = screen(w.h.state(), r0.max);
    w.pointer(from, None);
    w.pointer(from, Some(true));
    w.quick = quick;
    let (mut without, mut after, mut old, mut back) = (0, 0, 0, 0);
    let mut to = from;
    let outline = |w: &Window| {
        let a = w.h.state();
        // (a press is no drag before the pointer has gone a few points)
        let g = a.canvas.gesture.as_ref()?;
        let r = g.now.iter().find(|(n, _)| *n == chart)?.1;
        Some(Rect::from_min_max(screen(a, r.min), screen(a, r.max)))
    };
    let mut last = Rect::NOTHING;
    for k in 1..=60 {
        to = from + vec2(3.0 * k as f32, 2.0 * k as f32) * z;
        w.pointer(to, None);
        let Some(now) = outline(&w) else {
            assert!(k < 20, "no drag");
            continue;
        };
        last = now;
        if k == 50 {
            w.shot(&format!("resize-{}-{quick}-{slow}.png", size.0));
        }
        without += usize::from(!w.page_drawn() || !w.pictures().iter().any(|r| near(*r, last)));
        old += usize::from(canvas::live_rects(w.h.state()).is_none());
    }
    w.pointer(to, Some(false));
    for _ in 0..(4 * slow + 10) {
        let a = w.h.state();
        let whole = a.shown.as_ref().map(|s| s.0.seq) == a.loaded.as_ref().map(|l| l.seq)
            && a.canvas.gesture.is_none()
            && find(a, "clusteredColumnChart").1.width() > r0.width() + 1.0;
        if whole {
            break;
        }
        after += usize::from(!w.page_drawn() || !w.pictures().iter().any(|r| near(*r, last)));
        back += usize::from(canvas::live_rects(a).is_none());
        w.frame();
    }
    [without, after, old, back]
}

#[test]
fn a_visual_resized_keeps_its_drawing_however_long_the_next_one_takes() {
    let (wide, narrow) = ((1600.0, 960.0), (900.0, 700.0));
    for (size, orders) in [
        (wide, [(0, 0), (0, 4), (3, 3)]),
        (narrow, [(0, 15), (3, 2), (6, 4)]),
    ] {
        for (quick, slow) in orders {
            let n = resized(size, quick, slow);
            println!("{size:?}, {quick} at once then {slow} frames each: without {n:?}");
            let [without, after, old, back] = n;
            assert_eq!((without, after, back), (0, 0, 0), "{size:?}, {quick}, {slow}");
            // the first drawing made during the drag is shown once it is there, and one always is from then on
            assert!(old <= 3 + 2 * slow, "{size:?}, {quick}, {slow}: {old} frames");
        }
    }
}

#[test]
fn a_page_keeps_its_drawing_while_the_window_changes() {
    for slow in [0, 1, 4, 15, 1000] {
        let mut w = Window::new((1600.0, 960.0), slow.min(1));
        w.slow = slow;
        let mut without = Vec::new();
        for (what, frames) in [
            ("narrower", 60),
            ("wider", 60),
            ("zoom", 20),
            ("pane", 20),
            ("screen", 20),
            ("enlarged", 20),
            ("back", 20),
        ] {
            let mut n = 0;
            for k in 0..frames {
                let t = k as f32 / frames as f32;
                match what {
                    "narrower" => {
                        w.h.set_size(vec2(1600.0 - 1100.0 * t, 960.0 - 300.0 * t));
                    }
                    "wider" => {
                        w.h.set_size(vec2(500.0 + 1100.0 * t, 660.0 + 300.0 * t));
                    }
                    "zoom" => w.h.state_mut().view_zoom = Some(ViewZoom::Percent(50 + 5 * k as u16)),
                    "pane" if k == 0 => {
                        let p = &mut w.h.state_mut().prefs.panes;
                        p.data = !p.data;
                    }
                    "screen" if k % 5 == 0 => w.h.ctx.set_pixels_per_point(1.0 + 0.25 * (k / 5) as f32),
                    "enlarged" => {
                        if k == 0 {
                            let a = w.h.state_mut();
                            let page = canvas::page_items(a).unwrap().0;
                            let chart = find(a, "clusteredColumnChart").0;
                            crate::focus::enter(a, &page, &chart, false);
                        }
                        w.h.set_size(vec2(1600.0 - 600.0 * t, 960.0));
                    }
                    "back" if k == 0 => crate::focus::exit(w.h.state_mut()),
                    _ => {}
                }
                w.frame();
                if k > 3 {
                    assert_eq!(crate::focus::active(w.h.state()), what == "enlarged");
                }
                if slow == 1000 && k == frames / 2 {
                    w.shot(&format!("window-{what}.png"));
                }
                n += usize::from(!w.page_drawn());
            }
            without.push((what, n));
        }
        assert!(
            without.iter().all(|(_, n)| *n == 0),
            "{slow} frames a drawing: {without:?}"
        );
    }
}

/// Going to a visual enlarged, to the phone layout and back, the drawing of before stands in at its own shape
/// and nothing under the pointer is read on it, until the new one is there.
#[test]
fn a_drawing_of_something_else_is_neither_stretched_nor_read() {
    let mut w = Window::new((1600.0, 960.0), 1);
    let (chart, r) = find(w.h.state(), "clusteredColumnChart");
    let page = canvas::page_items(w.h.state()).unwrap().0;
    // a place of the page where a click selects a mark
    let mark = |a: &App| {
        let img = a.shown.as_ref().unwrap().1.as_ref().unwrap().clone();
        (0..40)
            .flat_map(|i| (0..40).map(move |j| (i, j)))
            .map(|(i, j)| r.min + vec2(r.width() * i as f32 / 40.0, r.height() * j as f32 / 40.0))
            .find(|p| {
                img.hit_at(p.x, p.y)
                    .is_some_and(|h| matches!(h.action, bicraft_render::hits::HitAction::Send { .. }))
            })
    };
    let at = mark(w.h.state()).expect("a mark to click");
    let shape = |r: Rect| r.width() / r.height();
    let own = shape(w.h.state().placed.unwrap().rect);
    w.slow = 40;
    for step in ["enlarged", "back", "phone", "page"] {
        let a = w.h.state_mut();
        match step {
            "enlarged" => crate::focus::enter(a, &page, &chart, false),
            "back" => crate::focus::exit(a),
            _ => a.mobile.on = step == "phone",
        }
        for _ in 0..4 {
            w.frame();
        }
        if matches!(step, "back" | "page") {
            // the page itself is among the drawings kept: it is there at once
            assert!(!w.h.state().stands_in, "{step}");
            w.settle();
            continue;
        }
        let before = w.h.state().answers;
        w.h.state_mut().last_action = None;
        let on = screen(w.h.state(), at);
        for pressed in [None, Some(true), Some(false)] {
            w.pointer(on, pressed);
        }
        w.frame();
        let a = w.h.state();
        assert!(w.left > 0, "{step}: still being drawn");
        assert_eq!(a.last_action, None, "{step}: a click read the drawing of before");
        assert_eq!(a.answers, before, "{step}");
        assert!(a.shown.is_some(), "{step}: the drawing stands in");
        let place = a.placed.unwrap().rect;
        let drawn = *w.pictures().last().expect("a drawing");
        assert!(
            place.expand(1.0).contains_rect(drawn),
            "{step}: {drawn:?} in {place:?}"
        );
        if step == "phone" {
            assert!((shape(drawn) - own).abs() < 0.05, "{step}: {drawn:?}");
        }
        w.slow = 1;
        w.left = w.left.min(1);
        w.settle();
        w.slow = 40;
    }
    // drawn, the page is read again
    let on = screen(w.h.state(), at);
    w.h.state_mut().last_action = None;
    for pressed in [None, Some(true), Some(false)] {
        w.pointer(on, pressed);
    }
    w.settle();
    assert!(w.h.state().last_action.is_some(), "a click on the page itself");
}
