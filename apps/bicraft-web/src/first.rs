//! From the picture of a phone's first page to the page itself (docs/dev/browser-app.md, "The first page on a phone").
//! `boot.js` shows the picture the server drew while the app is on its way; here the app takes what came with
//! it (the view, the snapshot), then stands in its place: scrolled as the reader left the picture, the last
//! touch on it given to the page, and the picture taken off once the page is as sharp.
//!
//! Role: navigate report page (wasm)

use bicraft_ui::App;
use bicraft_ui::phone::{self, Opened};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;

use crate::protocol;

/// The most the picture stays once the page is under it (seconds): a slow phone draws its pieces longer.
const MOST: f64 = 2.5;

fn member(key: &str) -> Option<(JsValue, JsValue)> {
    let window = web_sys::window()?;
    let first = js_sys::Reflect::get(&window, &JsValue::from_str(protocol::FIRST)).ok()?;
    let m = js_sys::Reflect::get(&first, &JsValue::from_str(key)).ok()?;
    (!m.is_null() && !m.is_undefined()).then_some((first, m))
}

fn call(key: &str, with: f64) -> Option<JsValue> {
    let (first, f) = member(key)?;
    let f = f.dyn_into::<js_sys::Function>().ok()?;
    f.call1(&first, &JsValue::from_f64(with)).ok()
}

/// Takes the promise `key` off the page, for its first asker, and waits for it.
async fn taken(key: &str) -> Option<JsValue> {
    let (first, promise) = member(key)?;
    let _ = js_sys::Reflect::set(&first, &JsValue::from_str(key), &JsValue::NULL);
    let v = JsFuture::from(promise.dyn_into::<js_sys::Promise>().ok()?)
        .await
        .ok()?;
    (!v.is_null() && !v.is_undefined()).then_some(v)
}

fn bytes(v: JsValue) -> Option<Vec<u8>> {
    Some(v.dyn_into::<js_sys::Uint8Array>().ok()?.to_vec())
}

/// The answer to the view the frame asked for before the app was there: its status and its body.
pub async fn session() -> Option<(u16, Vec<u8>)> {
    let pair: js_sys::Array = taken("session").await?.dyn_into().ok()?;
    let status = pair.get(0).as_f64()?;
    ((100.0..600.0).contains(&status)).then_some((status as u16, bytes(pair.get(1))?))
}

/// The snapshot the picture was drawn from, when it was asked in `language`.
pub async fn state(language: Option<&str>) -> Option<Vec<u8>> {
    let asked = member("language")?.1.as_string()?;
    if language.is_some_and(|l| l != asked) {
        return None;
    }
    bytes(taken("state").await?)
}

/// The images that came with the snapshot, by id.
pub async fn images() -> Vec<(String, Vec<u8>)> {
    let read = async {
        let pair: js_sys::Array = taken("images").await?.dyn_into().ok()?;
        let names: js_sys::Array = pair.get(0).dyn_into().ok()?;
        let all: js_sys::Uint8Array = pair.get(1).dyn_into().ok()?;
        let mut at = 0u32;
        let mut out = Vec::new();
        for n in names.iter() {
            let n: js_sys::Array = n.dyn_into().ok()?;
            let long = n.get(1).as_f64().filter(|l| (0.0..1e9).contains(l))? as u32;
            let end = at.checked_add(long).filter(|e| *e <= all.length())?;
            out.push((n.get(0).as_string()?, all.subarray(at, end).to_vec()));
            at = end;
        }
        Some(out)
    };
    read.await.unwrap_or_default()
}

/// The picture goes now, whatever is under it: it was another reader's, or nothing will take its place.
pub fn drop_picture() {
    let _ = call("done", 0.0);
}

/// What is left to do before the picture goes.
#[derive(Default)]
enum Step {
    #[default]
    Waits,
    /// The page is drawn where the picture was scrolled; the reader's touch, to be pressed then let go.
    Placed {
        at: f64,
        touch: Option<egui::Pos2>,
    },
    Pressed {
        at: f64,
        on: egui::Pos2,
    },
    /// The page has the finger; the picture stays until it is as sharp.
    Sharpens {
        at: f64,
    },
    Gone,
}

#[derive(Default)]
pub struct First {
    step: Step,
}

impl First {
    /// Whether the app has nothing of its own to show yet.
    pub fn waits(&self) -> bool {
        matches!(self.step, Step::Waits)
    }

    /// Before a frame: the touch that waited goes to the page as any other.
    pub fn touches(&mut self, input: &mut egui::RawInput) {
        let button = |on, pressed| egui::Event::PointerButton {
            pos: on,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        match self.step {
            Step::Placed { at, touch: Some(on) } => {
                input.events.push(egui::Event::PointerMoved(on));
                input.events.push(button(on, true));
                self.step = Step::Pressed { at, on };
            }
            Step::Pressed { at, on } => {
                input.events.push(button(on, false));
                input.events.push(egui::Event::PointerGone);
                self.step = Step::Sharpens { at };
            }
            Step::Placed { at, touch: None } => self.step = Step::Sharpens { at },
            _ => {}
        }
    }

    /// After a frame: where the page is, and whether the picture may go.
    pub fn follow(&mut self, app: &mut App, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        match self.step {
            Step::Gone => return,
            Step::Waits => match phone::opened(app, ctx) {
                Opened::NotYet => return,
                Opened::Other => self.gone(),
                Opened::Drawn { top, .. } => {
                    let shown = member("shown").and_then(|m| m.1.as_bool()) == Some(true);
                    let at = call("at", 0.0).and_then(|v| v.dyn_into::<js_sys::Array>().ok());
                    let Some(at) = at.filter(|_| shown) else {
                        self.gone();
                        return;
                    };
                    let n = |i: u32| at.get(i).as_f64().unwrap_or(-1.0) as f32;
                    phone::read_from(app, n(0));
                    let touch = (n(1) >= 0.0 && n(2) >= 0.0).then(|| egui::pos2(n(1), n(2)));
                    let _ = call("live", f64::from(top));
                    self.step = Step::Placed { at: now, touch };
                }
            },
            Step::Placed { .. } | Step::Pressed { .. } => {}
            Step::Sharpens { at } => {
                let sharp = matches!(
                    phone::opened(app, ctx),
                    Opened::Drawn { sharp: true, .. } | Opened::Other
                );
                let touched = ctx.input(|i| i.pointer.any_down());
                if sharp || touched || now - at > MOST {
                    self.gone();
                    return;
                }
            }
        }
        ctx.request_repaint();
    }

    fn gone(&mut self) {
        self.step = Step::Gone;
        drop_picture();
    }
}
