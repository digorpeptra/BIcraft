//! A press belongs to what was under the pointer when it went down, and is as long as the hand made
//! it, whatever the window draws before the release (G1224). Two things came between them. egui
//! times a press and its release by the frames that take them in: the look of a button under the
//! pointer, drawn anew between the two, a second of it on a slow machine, made a press of 60 ms a
//! long one, which is no click ([`Held`]). And a click was read on the page as drawn at the release:
//! an answer of the server come meanwhile sent it to what had taken the place ([`Press`]).
//! Role: interact button (ui)

use std::time::Duration;

use bicraft_render::hits::Hit;
use egui::{Context, Event, Plugin, PointerButton, RawInput, Ui};

use crate::App;

/// Seconds between two frames while something is held: a longer wait is the window's.
const PACE: f64 = 0.05;
/// Seconds from one frame to the next past which the window was late.
const LATE: f64 = 0.1;

/// Adds what late frames took, since the press, to the time a click may last: for everything in the
/// window, egui's own long press of a finger too.
#[derive(Default)]
pub struct Held {
    /// The time of the last frame, and what a click may last when the window is on time.
    last: Option<(f64, f64)>,
    /// Seconds the window was late since the press.
    late: f64,
}

impl Plugin for Held {
    fn debug_name(&self) -> &'static str {
        "a press is as long as the hand made it"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        // as the frame before left them
        let (before, down) = ctx.input(|i| (i.time, i.pointer.any_down()));
        let (last, usual) = self
            .last
            .unwrap_or_else(|| (before, ctx.options(|o| o.input_options.max_click_duration)));
        let now = input.time.unwrap_or(last + f64::from(input.predicted_dt));
        self.last = Some((now, usual));
        self.late = if down {
            self.late + (now - last - LATE).max(0.0)
        } else {
            0.0
        };
        let lasts = usual + self.late;
        if ctx.options(|o| o.input_options.max_click_duration) != lasts {
            ctx.options_mut(|o| o.input_options.max_click_duration = lasts);
        }
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        // frames on time tell a hand that holds from a window that is late
        let ctx = ui.ctx();
        if ctx.input(|i| i.pointer.any_down() && i.pointer.could_any_button_be_click()) {
            ctx.request_repaint_after(Duration::from_secs_f64(PACE));
        }
    }
}

/// What the primary button, or a finger, went down on, on the page as it was shown then.
pub(crate) struct Press {
    /// The page, by its place in the report.
    page: Option<usize>,
    hit: Option<Hit>,
}

/// Notes a press of this frame. Called before anything new is taken in: the page is still the one
/// the hand saw.
pub(crate) fn note(app: &mut App, ctx: &Context) {
    let (pressed, held) = ctx.input(|i| {
        let pressed = i.events.iter().find_map(|e| match e {
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed: true,
                ..
            } => Some(*pos),
            _ => None,
        });
        (pressed, i.pointer.any_down() || i.pointer.any_released())
    });
    if let Some(at) = pressed {
        app.press = Some(Press {
            page: app.shown.as_ref().map(|(k, _)| k.page),
            hit: app.hit_at_screen(at),
        });
    } else if !held {
        app.press = None;
    }
}

/// The region of the page a click at `at` is on: the one pressed.
pub(crate) fn clicked_hit(app: &App, at: egui::Pos2) -> Option<Hit> {
    match &app.press {
        Some(p) => p.hit.clone(),
        None => app.hit_at_screen(at),
    }
}

/// Whether another page took the place of the one pressed.
pub(crate) fn page_left(app: &App) -> bool {
    app.press
        .as_ref()
        .zip(app.shown.as_ref())
        .is_some_and(|(p, (k, _))| p.page != Some(k.page))
}
