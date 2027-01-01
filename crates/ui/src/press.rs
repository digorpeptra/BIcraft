//! A press belongs to what was under the pointer when it went down, and is as long as the hand made
//! it, whatever the window draws before the release (G1224). Two things came between them. egui
//! times a press and its release by the frames that take them in: the look of a button under the
//! pointer, drawn anew between the two, a second of it on a slow machine, made a press of 60 ms a
//! long one, which is no click ([`Held`]). And a click was read on the page as drawn at the release:
//! an answer of the server come meanwhile sent it to what had taken the place ([`Press`]).
//!
//! A browser dates its events ([`Hand`]): there a press, and the time between two clicks, are what the hand
//! made them. Elsewhere they are told from the frames that came late.
//! Role: interact button (ui)

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bicraft_render::hits::Hit;
use egui::{Context, Event, Plugin, PointerButton, RawInput, Ui};

use crate::App;

/// Seconds between two frames while something is held: a longer wait is the window's.
const PACE: f64 = 0.05;
/// Seconds from one frame to the next past which the window was late.
const LATE: f64 = 0.1;

/// The most a window is late for (seconds): what comes after is a click of its own, for a window nobody drew
/// for longer slept.
const LATEST: f64 = 2.0;

/// The most a hand is told of before the window takes it in.
const MOST: usize = 64;

/// When the primary button, or a finger, went down or up, as the browser dates it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stamp {
    pub down: bool,
    /// Seconds, on any clock.
    pub at: f64,
}

/// What the shell saw of the hand since the last frame ([`Stamp`]s, the oldest first).
#[derive(Debug, Clone, Default)]
pub struct Hand(Arc<Mutex<VecDeque<Stamp>>>);

impl Hand {
    /// The shell's word: called as the event comes, before the window is given it.
    pub fn moved(&self, stamp: Stamp) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if all.len() >= MOST {
            all.pop_front();
        }
        all.push_back(stamp);
    }

    /// The date of the next event of this side; what came before it and was given no frame is dropped.
    fn next(&self, down: bool) -> Option<f64> {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        while let Some(s) = all.pop_front() {
            if s.down == down {
                return Some(s.at);
            }
        }
        None
    }
}

/// A click: when the hand let go, and the time of the frame that took it in.
#[derive(Debug, Clone, Copy)]
struct Click {
    hand: f64,
    frame: f64,
}

/// Has every press last what the hand made of it, for everything in the window, egui's own long press of a
/// finger too, and two clicks be one double click by the time the hand took between them.
#[derive(Default)]
pub struct Held {
    hand: Option<Hand>,
    /// The time of the last frame, and what a click and the wait for a second one may last when the window is
    /// on time.
    last: Option<(f64, f64, f64)>,
    /// What it told egui for the last frame: anything else there now was set by somebody.
    told: Option<(f64, f64)>,
    /// Seconds the window was late since the press, and since the last click.
    late: f64,
    since_click: f64,
    /// The date of the press in progress.
    down: Option<f64>,
    /// The last two clicks, the latest first.
    clicks: [Option<Click>; 2],
}

impl Held {
    pub fn new(hand: Option<Hand>) -> Self {
        Held {
            hand,
            ..Self::default()
        }
    }

    /// What egui is to be told for the presses and releases of this frame, `now`, dated by the browser: how long
    /// a click may last, and the wait for a second one. `None`: nothing of this frame is dated.
    fn dated(&mut self, input: &RawInput, now: f64, usual: (f64, f64)) -> Option<(f64, f64)> {
        let hand = self.hand.clone()?;
        let mut said = None;
        for e in &input.events {
            let Event::PointerButton {
                button: PointerButton::Primary,
                pressed,
                ..
            } = e
            else {
                continue;
            };
            let Some(at) = hand.next(*pressed) else { continue };
            let [last, before] = self.clicks;
            // (as egui counts: this one after the last, the last after the one before)
            let twice = last.is_some_and(|l| at - l.hand < usual.1);
            let thrice = last.zip(before).is_some_and(|(l, b)| l.hand - b.hand < usual.1);
            let wait = match (last, before) {
                (Some(l), Some(b)) if twice && thrice => (now - l.frame).max(l.frame - b.frame) + AFTER,
                (Some(l), _) if twice => now - l.frame + AFTER,
                _ => 0.0,
            };
            let lasts = if *pressed {
                self.down = Some(at);
                usual.0
            } else if self.down.take().is_some_and(|from| at - from < usual.0) {
                self.clicks = [Some(Click { hand: at, frame: now }), last];
                f64::MAX
            } else {
                0.0
            };
            said = Some((lasts, wait));
        }
        said
    }
}

/// So little that two frames are never as near.
const AFTER: f64 = 1e-6;

impl Plugin for Held {
    fn debug_name(&self) -> &'static str {
        "a press is as long as the hand made it"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        // as the frame before left them
        let (before, down, clicked) =
            ctx.input(|i| (i.time, i.pointer.any_down(), i.pointer.primary_clicked()));
        let set = ctx.options(|o| {
            (
                o.input_options.max_click_duration,
                o.input_options.max_double_click_delay,
            )
        });
        let (last, usual, wait) = match self.last {
            Some(l) if self.told == Some(set) => l,
            l => (l.map_or(before, |l| l.0), set.0, set.1),
        };
        let now = input.time.unwrap_or(last + f64::from(input.predicted_dt));
        self.last = Some((now, usual, wait));
        let late = (now - last - LATE).max(0.0);
        self.late = if down { self.late + late } else { 0.0 };
        self.since_click = if clicked { late } else { self.since_click + late }.min(LATEST);
        let (lasts, wait) = self
            .dated(input, now, (usual, wait))
            .unwrap_or((usual + self.late, wait + self.since_click));
        self.told = Some((lasts, wait));
        ctx.options_mut(|o| {
            o.input_options.max_click_duration = lasts;
            o.input_options.max_double_click_delay = wait;
        });
    }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        // frames on time tell a hand that holds, or that is done clicking, from a window that is late
        let ctx = ui.ctx();
        let wait = self.last.map_or(0.0, |l| l.2);
        let waits = ctx.input(|i| {
            let holds = i.pointer.any_down() && i.pointer.could_any_button_be_click();
            holds || (self.hand.is_none() && f64::from(i.pointer.time_since_last_click()) < wait + PACE)
        });
        if waits {
            ctx.request_repaint_after(Duration::from_secs_f64(PACE));
        }
    }
}

/// What the primary button, or a finger, went down on, on the page as it was shown then.
pub(crate) struct Press {
    /// The page, by its place in the report.
    page: Option<usize>,
    hit: Option<Hit>,
    /// The visual there, for the editor.
    visual: Option<String>,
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
            // (a drawing that stands in for the page wanted is not what the hand meant)
            hit: app.hit_at_screen(at).filter(|_| !app.stands_in),
            visual: crate::canvas::at_screen(app, at).filter(|_| !app.stands_in),
        });
    } else if !held {
        app.press = None;
    }
}

/// Whether the hand that is down drags: it moved, or holds on. What left the pointer by itself, moved by somebody
/// else, is pressed still and not dragged, though egui says so of what is both clicked and dragged.
pub(crate) fn drags(ctx: &Context) -> bool {
    ctx.input(|i| i.pointer.is_decidedly_dragging())
}

/// The region of the page a click at `at` is on: the one pressed.
pub(crate) fn clicked_hit(app: &App, at: egui::Pos2) -> Option<Hit> {
    match &app.press {
        Some(p) => p.hit.clone(),
        None => app.hit_at_screen(at),
    }
}

/// The visual a click of the editor is on: the one pressed; `None`: no press is known.
pub(crate) fn clicked_visual(app: &App) -> Option<Option<&str>> {
    app.press.as_ref().map(|p| p.visual.as_deref())
}

/// Whether another page took the place of the one pressed.
pub(crate) fn page_left(app: &App) -> bool {
    app.press
        .as_ref()
        .zip(app.shown.as_ref())
        .is_some_and(|(p, (k, _))| p.page != Some(k.page))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Modifiers, pos2};

    /// The clicks a window counts (1, 2 or 3 for each), given its frames: their time and what the hand did, dated.
    fn clicks(dated: bool, frames: &[(f64, &[(bool, f64)])]) -> Vec<u32> {
        let ctx = Context::default();
        let hand = Hand::default();
        ctx.add_plugin(Held::new(dated.then(|| hand.clone())));
        let mut out = Vec::new();
        for (time, did) in frames {
            for (down, at) in *did {
                hand.moved(Stamp { down: *down, at: *at });
            }
            let event = |(down, _): &(bool, f64)| Event::PointerButton {
                pos: pos2(10.0, 10.0),
                button: PointerButton::Primary,
                pressed: *down,
                modifiers: Modifiers::NONE,
            };
            let input = RawInput {
                time: Some(*time),
                events: did.iter().map(event).collect(),
                ..RawInput::default()
            };
            let mut drawn = ctx.run_ui(input, |ui| {
                ui.input(|i| {
                    let b = PointerButton::Primary;
                    if i.pointer.button_triple_clicked(b) {
                        out.push(3);
                    } else if i.pointer.button_double_clicked(b) {
                        out.push(2);
                    } else if i.pointer.button_clicked(b) {
                        out.push(1);
                    }
                });
            });
            drawn.textures_delta.clear();
        }
        out
    }

    const DOWN: bool = true;
    const UP: bool = false;

    #[test]
    fn a_browsers_clicks_are_told_by_the_time_of_the_hand() {
        // two clicks 0.2 s apart, their frames a second and a half from one another
        let twice: [(f64, &[(bool, f64)]); 5] = [
            (0.0, &[]),
            (1.0, &[(DOWN, 1.0)]),
            (2.5, &[(UP, 1.05)]),
            (4.0, &[(DOWN, 1.2)]),
            (5.5, &[(UP, 1.25)]),
        ];
        assert_eq!(clicks(true, &twice), [1, 2]);
        // and a third at once is the third
        let mut thrice = twice.to_vec();
        thrice.extend([(7.0, &[(DOWN, 1.4)][..]), (8.5, &[(UP, 1.45)][..])]);
        assert_eq!(clicks(true, &thrice), [1, 2, 3]);
        // two clicks nearly a second apart, whose frames come one after the other
        let apart: [(f64, &[(bool, f64)]); 5] = [
            (0.0, &[]),
            (1.80, &[(DOWN, 1.0)]),
            (1.82, &[(UP, 1.05)]),
            (1.90, &[(DOWN, 1.85)]),
            (1.98, &[(UP, 1.95)]),
        ];
        assert_eq!(clicks(true, &apart), [1, 1]);
        // held for more than a second, on a window that took both in at once
        let held: [(f64, &[(bool, f64)]); 3] = [(0.0, &[]), (2.30, &[(DOWN, 1.0)]), (2.35, &[(UP, 2.3)])];
        assert!(clicks(true, &held).is_empty());
        // short, over a frame of two seconds
        let short: [(f64, &[(bool, f64)]); 3] = [(0.0, &[]), (1.0, &[(DOWN, 1.0)]), (3.0, &[(UP, 1.1)])];
        assert_eq!(clicks(true, &short), [1]);
    }

    #[test]
    fn without_dates_a_second_click_waits_for_a_window_that_is_late() {
        // the first click's own drawing takes a second, the second click comes meanwhile
        let late: [(f64, &[(bool, f64)]); 5] = [
            (0.0, &[]),
            (0.05, &[(DOWN, 0.0)]),
            (0.10, &[(UP, 0.0)]),
            (1.10, &[(DOWN, 0.0)]),
            (1.15, &[(UP, 0.0)]),
        ];
        assert_eq!(clicks(false, &late), [1, 2]);
        // a window on time, and a hand that takes its own
        let mut slow: Vec<(f64, &[(bool, f64)])> =
            vec![(0.0, &[]), (0.05, &[(DOWN, 0.0)]), (0.10, &[(UP, 0.0)])];
        slow.extend((3..20).map(|i| (0.05 * f64::from(i), &[][..])));
        slow.extend([(1.0, &[(DOWN, 0.0)][..]), (1.05, &[(UP, 0.0)][..])]);
        assert_eq!(clicks(false, &slow), [1, 1]);
    }
}
