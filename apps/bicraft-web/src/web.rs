//! The browser shell: the eframe web runner over [`bicraft_ui::App`] with the browser's
//! [`Shell`] (no file dialog, no Connect: the server and the file are the page's; the title is
//! `document.title`), and the data source it drives (no threads in a browser: requests run as
//! futures on the page's event loop).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_render::face_server;
use bicraft_render::fallback::Ask;
use bicraft_ui::App;
use bicraft_ui::control::{Job, Ticket};
use bicraft_ui::logo::Logo;
use bicraft_ui::outline::{self, Entry, FieldKind, Follower, Operable, Outline};
use bicraft_ui::reading::Chrome;
use bicraft_ui::remote::{Failure, asset_ids};
use bicraft_ui::shell::{Caps, OpenSlot, PrefsStore, Shell, SignOutSlot};
use bicraft_ui::source::{Assets, Driver, EmbedCall, Link, Loaded, Origin, Request, Running, Server, Update};
use bicraft_ui::window_words::{self, Element, Used, WindowWords};
use serde_json::Value;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::{JsFuture, spawn_local};

use crate::first::{self, First};
use crate::places::{self, Place, Taken};
use crate::protocol::{self, Config, Refetch, Route};

const CANVAS_ID: &str = "bicraft_canvas";
const LOADING_ID: &str = "bicraft_loading";
/// The interaction token's header (`bicraft_view::TOKEN_HEADER`).
const TOKEN_HEADER: &str = "X-Bicraft-Token";

/// Starts the app on the page's canvas.
pub fn start() {
    spawn_local(async {
        let Some(window) = web_sys::window() else {
            return;
        };
        let Some(document) = window.document() else {
            return;
        };
        let loading = document.get_element_by_id(LOADING_ID);
        let Some(canvas) = document
            .get_element_by_id(CANVAS_ID)
            .and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok())
        else {
            if let Some(el) = &loading {
                el.set_text_content(Some("BIcraft: this page has no canvas."));
            }
            return;
        };
        Browser::watch_sight(&document);
        let lang = window
            .navigator()
            .language()
            .filter(|l| !l.is_empty() && l.len() <= 40)
            .unwrap_or_else(|| "en-US".into());
        let location = window.location();
        let pathname = location.pathname().unwrap_or_default();
        // the embed page (docs/dev/embedding.md): its token from the URL fragment, which is then
        // taken off the address so it is not kept in the history or copied with the link
        let embed = protocol::is_embed(&pathname);
        let search = location.search().unwrap_or_default();
        if embed {
            let token = protocol::embed_token(&location.hash().unwrap_or_default());
            if let Ok(h) = window.history() {
                let _ = h.replace_state_with_url(&JsValue::NULL, "", Some(&format!("{pathname}{search}")));
            }
            if token.is_some() {
                listen_for_renewals(&window);
            }
            EMBED.with(|e| *e.borrow_mut() = token);
        }
        // the reader's language: the embed token's, else the server's answer (the address's, the
        // browser's or the server's own), which a choice kept in the page goes before unless the
        // address gave it
        let token_lang = token_language();
        let page_lang = meta("bicraft-language")
            .as_deref()
            .and_then(protocol::language_tag);
        let mut shell = shell();
        shell.lang_given =
            token_lang.is_some() || meta("bicraft-language-given").is_some_and(|given| given == "1");
        let lang = page_lang.unwrap_or(lang);
        OWN_LANGUAGE.with(|l| l.borrow_mut().clone_from(&lang));
        shell.hand = Some(watch_hand(&window));
        let served = protocol::workspace_of(&pathname).is_some();
        if served {
            shell.tell_language = Some(Box::new(say_language));
        }
        let mut app = App::new(token_lang.as_deref().unwrap_or(&lang), shell);
        if served {
            say_language(&app.ui_tag);
        }
        // `?embed=1` (and every embed page): the report alone (`tabs`, `page`)
        let query = if embed {
            format!("embed=1&{}", search.trim_start_matches('?'))
        } else {
            search.clone()
        };
        if let Some((chrome, page)) = bicraft_ui::reading::from_query(&query) {
            app.chrome = chrome;
            app.start_page = page;
        } else if app.shell.no_commands && Config::from_meta(meta).control_token.is_none() {
            // `bicraft-cli view`: the page follows a file, so it opens as the viewer; an agent's
            // page (`--control`) keeps the whole app, whose views and forms it may ask for
            app.chrome = Chrome::Viewer;
        }
        // `?play=20s`: the pages turn by themselves once the report is there
        app.play.asked = bicraft_ui::play::from_query(&search);
        // the UI control channel, when the server relays one (`bicraft-cli view --control`)
        let control = Relay::start(&mut app, &pathname);
        app.open_server(Server {
            url: location.origin().unwrap_or_default(),
            workspace: protocol::workspace_of(&pathname).unwrap_or_else(|| "view".into()),
            token: String::new(),
        });
        // WebGPU where the browser has it, else WebGL2 (wgpu's own fallback); `?webgl` forces
        // WebGL2 (a browser whose WebGPU misbehaves)
        let mut options = eframe::WebOptions::default();
        if protocol::wants_webgl(&location.search().unwrap_or_default())
            && let eframe::egui_wgpu::WgpuSetup::CreateNew(create) = &mut options.wgpu_options.wgpu_setup
        {
            create.instance_descriptor.backends = eframe::wgpu::Backends::GL;
        }
        // F5 and Alt+N are the app's: the page stops the browser's reload (Ctrl+F5 and Ctrl+R
        // still reload); Ctrl+N is never handed to a page, so New is Alt+N here
        let on_key = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |e: web_sys::KeyboardEvent| {
            // out of the frame: the key is the browser's, and eframe, which keeps every Tab, is not
            // told of it
            let way = if e.shift_key() { 0 } else { 1 };
            // WebKit on Linux names Shift+Tab by its place on the keyboard alone
            if (e.key() == "Tab" || e.code() == "Tab")
                && !(e.ctrl_key() || e.alt_key() || e.meta_key())
                && WAYS_OUT.with(|w| w.get()[way])
            {
                WAYS_OUT.with(|w| w.set([false; 2]));
                LEFT.with(|l| l.set(true));
                e.stop_immediate_propagation();
                return;
            }
            let (key, ctrl, shift, alt, meta) =
                (e.key(), e.ctrl_key(), e.shift_key(), e.alt_key(), e.meta_key());
            // F6 alone leaves a frame for the browser's own controls: the page around it is not ours
            let leaves = embed && key == "F6" && !ctrl;
            if (protocol::stops_browser_key(&key, &e.code(), ctrl, shift, alt, meta) && !leaves)
                || (protocol::is_find_key(&key, ctrl, shift, alt, meta) && FINDS.with(Cell::get))
            {
                e.prevent_default();
            }
        });
        let _ = window.add_event_listener_with_callback_and_bool(
            "keydown",
            on_key.as_ref().unchecked_ref(),
            true,
        );
        on_key.forget();
        // the page going (its browser tab or window closed, another page loaded): the document
        // views its tabs hold go on the server now, not after `--view-idle`; a page kept for the
        // back button keeps them (it may come back)
        let on_hide =
            Closure::<dyn FnMut(web_sys::PageTransitionEvent)>::new(|e: web_sys::PageTransitionEvent| {
                let held = HELD.with(|h| h.borrow_mut().page_hidden(e.persisted()));
                for (url, token) in held {
                    close_now(&url, &token);
                }
            });
        let _ = window.add_event_listener_with_callback("pagehide", on_hide.as_ref().unchecked_ref());
        on_hide.forget();
        let result = eframe::WebRunner::new()
            .start(
                canvas,
                options,
                Box::new(move |cc| {
                    if let Some(c) = &control {
                        *c.ctx.borrow_mut() = Some(cc.egui_ctx.clone());
                    }
                    if let Some(w) = web_sys::window() {
                        follow_back(&w, cc.egui_ctx.clone());
                    }
                    let words = Words::start(cc.egui_ctx.clone());
                    cc.egui_ctx.add_plugin(bicraft_ui::spoken::Speaker::default());
                    cc.egui_ctx.add_plugin(WindowWords::default());
                    Ok(Box::new(Runner(
                        app,
                        control,
                        Follower::default(),
                        words,
                        First::default(),
                    )))
                }),
            )
            .await;
        if let Some(el) = loading {
            match result {
                Ok(()) => el.remove(),
                // `boot.js` says so in words, with the link to the HTML page
                Err(e) => {
                    let _ = el.set_attribute(protocol::NO_START_WHY, &format!("{e:?}"));
                    if let Ok(event) = web_sys::Event::new(protocol::NO_START_EVENT) {
                        let _ = el.dispatch_event(&event);
                    }
                }
            }
        }
    });
}

thread_local! {
    /// Whether Shift+Tab, then Tab, leave the page from where the focus is
    /// ([`bicraft_ui::keyboard::leaves`]), as of the last frame.
    static WAYS_OUT: Cell<[bool; 2]> = const { Cell::new([false; 2]) };
    /// Whether Ctrl+F and Ctrl+H are the app's ([`bicraft_ui::keyboard::finds`]), as of the last frame.
    static FINDS: Cell<bool> = const { Cell::new(false) };
    /// The keyboard's focus left the page since the last frame.
    static LEFT: Cell<bool> = const { Cell::new(false) };
    /// The browser holds a step back that closes what is open ([`hold_back`]).
    static HELD_BACK: Cell<bool> = const { Cell::new(false) };
    /// The browser went back over it since the last frame.
    static BACK: Cell<bool> = const { Cell::new(false) };
}

/// Puts a step in the browser's history that its back button takes in place of leaving the page, or takes
/// it off again.
fn hold_back(on: bool) {
    let Some(history) = web_sys::window().and_then(|w| w.history().ok()) else {
        return;
    };
    if HELD_BACK.with(|h| h.replace(on)) == on {
        return;
    }
    let _ = if on {
        history.push_state_with_url(&JsValue::NULL, "", None)
    } else {
        history.back()
    };
}

/// Something is to be drawn, or was: the page gives the app each of the browser's frames for a while
/// (`bicraftAwake` in `crates/view/src/webui/boot.js`), where it has a few a second when nobody touches it.
fn awake() {
    let Some(window) = web_sys::window() else { return };
    if let Ok(f) = js_sys::Reflect::get(&window, &JsValue::from_str("bicraftAwake"))
        && let Some(f) = f.dyn_ref::<js_sys::Function>()
    {
        let _ = f.call0(&JsValue::NULL);
    }
}

/// Follows the browser's back button, for [`hold_back`].
fn follow_back(window: &web_sys::Window, ctx: egui::Context) {
    let on_back = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
        if HELD_BACK.with(|h| h.replace(false)) {
            BACK.with(|b| b.set(true));
            ctx.request_repaint();
        }
    });
    let _ = window.add_event_listener_with_callback("popstate", on_back.as_ref().unchecked_ref());
    on_back.forget();
}

struct Runner(App, Option<Rc<Relay>>, Follower, Rc<Words>, First);

impl eframe::App for Runner {
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        for id in self.3.pressed.take() {
            let used = window_words::operate(&mut self.0, ctx, &mut input.events, &id);
            if used == Some(Used::Entered) {
                focus_canvas();
            }
        }
        self.4.touches(input);
    }
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        awake();
        if LEFT.with(|l| l.replace(false)) {
            bicraft_ui::keyboard::left(&mut self.0, ctx);
        }
        // a renewed embed token gave another language
        if let Some(tag) = NEW_LANGUAGE.with(RefCell::take) {
            self.0.speak(&tag);
        }
        self.0.logic(ctx);
        for action in self.3.used.take() {
            outline::operate(&mut self.0, action);
        }
        if let Some(c) = &self.1 {
            c.send_replies();
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.0.ui(ui);
        let ways = [true, false].map(|back| bicraft_ui::keyboard::leaves(&self.0, back));
        WAYS_OUT.with(|w| w.set(ways));
        FINDS.with(|f| f.set(bicraft_ui::keyboard::finds(&self.0, ui.ctx())));
        // (until the report is there, the words are those that came with the picture of its page)
        if let Some(o) = self.2.changed(&self.0).filter(|o| {
            let nothing = o.title.is_empty() && o.message.is_empty();
            !(nothing && self.4.waits())
        }) {
            write_words(&o);
            self.3.controls.replace(controls(&o));
            self.3
                .entries
                .replace(o.visuals.into_iter().filter_map(|v| v.entry).collect());
        }
        if let Some(copy) = window_words::changed(&self.0, ui.ctx()) {
            write_window(&copy);
        }
        // the frame before's: its accessibility tree is made once it is drawn
        if let Some(said) = bicraft_ui::spoken::listen(&self.0, ui.ctx()) {
            say(&said);
        }
        self.4.follow(&mut self.0, ui.ctx());
    }
}

/// Says `text` through the page's focus region (`webui/app.html`), read at once in place of what
/// was being read, as a screen reader does when the focus moves. The same words said again (two
/// buttons of one name) differ by a no-break space, or nothing would be read.
fn say(text: &str) -> Option<()> {
    let e = web_sys::window()?
        .document()?
        .get_element_by_id(protocol::WORDS_FOCUS_ID)?;
    let same = e.text_content().is_some_and(|t| t == text);
    let again = format!("{text}\u{a0}");
    e.set_text_content(Some(if same { &again } else { text }));
    Some(())
}

/// The controls of the report in words: the reader actions of those written last, by the
/// element's id, the slicers whose filter is typed, and the actions a screen reader asked for since
/// the last frame.
struct Words {
    controls: RefCell<Vec<(String, Value)>>,
    entries: RefCell<Vec<Entry>>,
    used: RefCell<Vec<Value>>,
    /// The controls of the window in words used since the last frame, by id.
    pressed: RefCell<Vec<String>>,
    listener: RefCell<Option<Closure<dyn FnMut(web_sys::Event)>>>,
}

impl Words {
    /// One listener for all of them, on their container: the controls are written again each time
    /// the report changes.
    fn start(ctx: egui::Context) -> Rc<Words> {
        let words = Rc::new(Words {
            controls: RefCell::default(),
            entries: RefCell::default(),
            used: RefCell::default(),
            pressed: RefCell::default(),
            listener: RefCell::new(None),
        });
        let w = Rc::downgrade(&words);
        let on_click = Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
            let Some(words) = w.upgrade() else { return };
            let Some(id) = e
                .target()
                .and_then(|t| t.dyn_into::<web_sys::Element>().ok())
                .map(|t| t.id())
            else {
                return;
            };
            let action = words
                .controls
                .borrow()
                .iter()
                .find(|(k, _)| *k == id)
                .map(|(_, a)| a.clone())
                .or_else(|| {
                    let entries = words.entries.borrow();
                    let e = entries
                        .iter()
                        .find(|e| protocol::words_control_id(&e.key) == id)?;
                    let typed: Vec<String> = e
                        .fields
                        .iter()
                        .map(|f| typed(&protocol::words_control_id(&f.key)))
                        .collect();
                    Some(e.action(&typed))
                });
            if let Some(a) = action {
                words.used.borrow_mut().push(a);
            } else if let Some(id) = protocol::window_control(&id) {
                words.pressed.borrow_mut().push(id.to_string());
            } else {
                return;
            }
            ctx.request_repaint();
        });
        let doc = web_sys::window().and_then(|w| w.document());
        for id in [protocol::WORDS_REPORT_ID, protocol::WORDS_WINDOW_ID] {
            if let Some(part) = doc.as_ref().and_then(|d| d.get_element_by_id(id)) {
                let _ = part.add_event_listener_with_callback("click", on_click.as_ref().unchecked_ref());
            }
        }
        *words.listener.borrow_mut() = Some(on_click);
        words
    }
}

/// What the box `id` of the report in words holds.
fn typed(id: &str) -> String {
    let e = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id(id));
    match e.map(|e| e.dyn_into::<web_sys::HtmlInputElement>()) {
        Some(Ok(input)) => input.value(),
        Some(Err(e)) => e
            .dyn_into::<web_sys::HtmlSelectElement>()
            .map(|s| s.value())
            .unwrap_or_default(),
        None => String::new(),
    }
}

/// Gives the page's keyboard focus to the canvas, whose keys the app reads.
fn focus_canvas() -> Option<()> {
    let canvas = web_sys::window()?.document()?.get_element_by_id(CANVAS_ID)?;
    canvas.dyn_into::<web_sys::HtmlElement>().ok()?.focus().ok()
}

/// Writes the full app's window in words in the page (`bicraft_ui::window_words`), as text and
/// never as HTML. What did not change stays the same element, so a screen reader keeps its place;
/// when the control it used is gone (a dialog opened over it), the keyboard goes to the canvas.
fn write_window(copy: &[Element]) -> Option<()> {
    let doc = web_sys::window()?.document()?;
    let root = doc.get_element_by_id(protocol::WORDS_WINDOW_ID)?;
    let inside = || doc.active_element().is_some_and(|e| root.contains(Some(&e)));
    let had = inside();
    write_children(&doc, &root, copy);
    if had && !inside() {
        focus_canvas();
    }
    Some(())
}

/// Makes the children of `parent` those of `wanted`, keeping the elements that are there.
fn write_children(doc: &web_sys::Document, parent: &web_sys::Element, wanted: &[Element]) {
    let mut at = parent.first_element_child();
    for w in wanted {
        let id = match w.id.as_str() {
            "" => String::new(),
            id => protocol::window_control_id(id),
        };
        let same = |e: &web_sys::Element| e.id() == id && e.tag_name().eq_ignore_ascii_case(w.tag);
        // the control further on: what is before it is gone
        if !id.is_empty()
            && !at.as_ref().is_some_and(same)
            && let Some(later) = doc.get_element_by_id(&id).filter(same)
            && later.parent_element().as_ref() == Some(parent)
        {
            while let Some(gone) = at.take().filter(|e| *e != later) {
                at = gone.next_element_sibling();
                gone.remove();
            }
            at = Some(later);
        }
        let e = match at.take() {
            Some(e) if same(&e) => {
                at = e.next_element_sibling();
                e
            }
            next => {
                let Ok(e) = doc.create_element(w.tag) else {
                    continue;
                };
                if !id.is_empty() {
                    e.set_id(&id);
                }
                let _ = parent.insert_before(&e, next.as_deref());
                at = next;
                e
            }
        };
        for name in e.get_attribute_names().iter().filter_map(|n| n.as_string()) {
            if name != "id" && !w.attributes.iter().any(|(n, _)| *n == name) {
                let _ = e.remove_attribute(&name);
            }
        }
        for (name, value) in &w.attributes {
            if e.get_attribute(name).as_ref() != Some(value) {
                let _ = e.set_attribute(name, value);
            }
        }
        if !w.children.is_empty() {
            if e.first_element_child().is_none() {
                e.set_text_content(None);
            }
            write_children(doc, &e, &w.children);
        } else if e.first_element_child().is_some() || e.text_content().as_ref() != Some(&w.text) {
            e.set_text_content(Some(&w.text));
        }
    }
    while let Some(gone) = at {
        at = gone.next_element_sibling();
        gone.remove();
    }
}

/// Every control of an outline: its element's id and its action.
fn controls(o: &Outline) -> Vec<(String, Value)> {
    let items = o.visuals.iter().flat_map(|v| {
        let read_on = v.more.iter().chain(&v.points_more);
        let clear = v.entry.iter().map(|e| &e.clear);
        v.items
            .iter()
            .chain(&v.points)
            .chain(&v.levels)
            .chain(read_on)
            .chain(clear)
    });
    o.pages
        .iter()
        .chain(items)
        .map(|c| (protocol::words_control_id(&c.key), c.action.clone()))
        .collect()
}

/// Writes the report in words in the page's visually hidden copy (`webui/app.html`), which screen
/// readers read in place of the canvas (docs/dev/interface.md, "Screen readers in the browser"). Every word of the
/// report
/// goes in as text, never as HTML. Its controls (the page tabs, a slicer's items and boxes, a
/// visual's data points and levels) are out of the Tab order, which goes through the canvas: a
/// screen reader finds them where it reads, and the one it used keeps the focus when the words are
/// written again, or gives it to its visual's heading when it is no longer there. What was typed in
/// a box and not applied stays in it.
fn write_words(o: &Outline) -> Option<()> {
    let doc = web_sys::window()?.document()?;
    let add = |to: &web_sys::Element, tag: &str, text: &str| -> Option<web_sys::Element> {
        let e = doc.create_element(tag).ok()?;
        e.set_text_content(Some(text));
        to.append_child(&e).ok()?;
        Some(e)
    };
    let _ = doc
        .get_element_by_id(protocol::WORDS_ID)?
        .set_attribute("lang", o.lang);
    // the canvas holds the page's keyboard focus and handles its keys, eframe's hidden input while a
    // text is typed: neither has a name of its own, nor is the input a second stop of Tab
    if let Some(canvas) = doc.get_element_by_id(CANVAS_ID) {
        let _ = canvas.set_attribute("role", "application");
        let _ = canvas.set_attribute("aria-label", &o.title);
    }
    if let Some(input) = doc
        .query_selector(&format!("#{CANVAS_ID} ~ input"))
        .ok()
        .flatten()
    {
        let _ = input.set_attribute("aria-label", &o.title);
        let _ = input.set_attribute("tabindex", "-1");
    }
    let status = doc.get_element_by_id(protocol::WORDS_STATUS_ID)?;
    let report = doc.get_element_by_id(protocol::WORDS_REPORT_ID)?;
    let focused = doc
        .active_element()
        .filter(|e| report.contains(Some(e)))
        .map(|e| {
            let heading = e
                .closest("section")
                .ok()
                .flatten()
                .and_then(|s| s.first_element_child());
            (e.id(), heading.map(|h| h.id()).unwrap_or_default())
        });
    let kept: Vec<(String, String, String)> = report
        .query_selector_all("input")
        .ok()
        .into_iter()
        .flat_map(|l| (0..l.length()).filter_map(move |i| l.item(i)))
        .filter_map(|n| n.dyn_into::<web_sys::HtmlInputElement>().ok())
        .filter(|i| i.value() != i.default_value())
        .map(|i| (i.id(), i.default_value(), i.value()))
        .collect();
    // the window's message, else the page just shown, whose name stays there: what is taken out at
    // the next change would not be read. The same words are not announced again
    let before = report
        .query_selector("h1")
        .ok()
        .flatten()
        .and_then(|h| h.text_content());
    let moved = before.is_some_and(|b| b != o.title);
    let said = status.text_content().unwrap_or_default();
    let words = match o.message.as_str() {
        "" if moved || said == o.title => o.title.as_str(),
        message => message,
    };
    if said != words {
        status.set_text_content(Some(words));
    }
    report.set_text_content(None);
    let _ = report.remove_attribute("aria-busy");
    if o.title.is_empty() {
        return None;
    }
    let control = |to: &web_sys::Element, c: &Operable, role: Option<&str>| -> Option<()> {
        let b = add(to, "button", &c.label)?;
        b.set_id(&protocol::words_control_id(&c.key));
        b.set_attribute("type", "button").ok()?;
        b.set_attribute("tabindex", "-1").ok()?;
        match role {
            Some(role) => {
                b.set_attribute("role", role).ok()?;
                b.set_attribute("aria-checked", if c.on { "true" } else { "false" })
                    .ok()
            }
            None if c.on => b.set_attribute("aria-current", "page").ok(),
            None => Some(()),
        }
    };
    // a toggle button: a data point
    let toggle = |to: &web_sys::Element, c: &Operable| -> Option<()> {
        control(to, c, None)?;
        let b = to.last_element_child()?;
        let _ = b.remove_attribute("aria-current");
        b.set_attribute("aria-pressed", if c.on { "true" } else { "false" })
            .ok()
    };
    let group = |to: &web_sys::Element, role: &str, label: &str| -> Option<web_sys::Element> {
        let g = add(to, "div", "")?;
        g.set_attribute("role", role).ok()?;
        g.set_attribute("aria-label", label).ok()?;
        Some(g)
    };
    let boxes = |to: &web_sys::Element, name: &str, e: &Entry| -> Option<()> {
        let g = group(to, "group", name)?;
        for f in &e.fields {
            let label = add(&g, "label", f.label)?;
            let id = protocol::words_control_id(&f.key);
            label.set_attribute("for", &id).ok()?;
            let tag = match f.kind {
                FieldKind::Choice(_) => "select",
                _ => "input",
            };
            let b = add(&g, tag, "")?;
            b.set_id(&id);
            b.set_attribute("tabindex", "-1").ok()?;
            match &f.kind {
                FieldKind::Choice(choices) => {
                    for (value, words) in choices {
                        let o = add(&b, "option", words)?;
                        o.set_attribute("value", value).ok()?;
                        if *value == f.value {
                            o.set_attribute("selected", "").ok()?;
                        }
                    }
                }
                kind => {
                    let ty = if *kind == FieldKind::Date { "date" } else { "text" };
                    b.set_attribute("type", ty).ok()?;
                    if *kind == FieldKind::Number {
                        b.set_attribute("inputmode", "decimal").ok()?;
                    }
                    b.set_attribute("value", &f.value).ok()?;
                    if let Some((_, _, typed)) = kept.iter().find(|(i, was, _)| *i == id && *was == f.value)
                        && let Some(input) = b.dyn_ref::<web_sys::HtmlInputElement>()
                    {
                        input.set_value(typed);
                    }
                }
            }
        }
        let apply = add(&g, "button", e.apply)?;
        apply.set_id(&protocol::words_control_id(&e.key));
        apply.set_attribute("type", "button").ok()?;
        apply.set_attribute("tabindex", "-1").ok()?;
        control(&g, &e.clear, None)
    };
    if !o.pages.is_empty() {
        let nav = add(&report, "nav", "")?;
        nav.set_attribute("aria-label", o.pages_label).ok()?;
        for p in &o.pages {
            control(&nav, p, None)?;
        }
    }
    add(&report, "h1", &o.title)?;
    for (i, v) in o.visuals.iter().enumerate() {
        let part = add(&report, "section", "")?;
        let heading = add(&part, "h2", &v.label)?;
        heading.set_id(&protocol::words_control_id(&format!("visual/{i}")));
        heading.set_attribute("tabindex", "-1").ok()?;
        for text in [&v.alt, &v.text].into_iter().flatten() {
            add(&part, "p", text)?;
        }
        if let Some(e) = &v.entry {
            boxes(&part, &v.label, e)?;
        }
        if !v.items.is_empty() {
            let role = if v.single { "radiogroup" } else { "group" };
            let each = if v.single { "radio" } else { "checkbox" };
            let g = group(&part, role, &v.label)?;
            for i in &v.items {
                control(&g, i, Some(each))?;
            }
        }
        match &v.values {
            Some(t) if !t.rows.is_empty() => {
                let table = add(&part, "table", "")?;
                add(&table, "caption", v.cut.as_deref().unwrap_or(&v.label))?;
                let head = add(&add(&table, "thead", "")?, "tr", "")?;
                for c in &t.columns {
                    add(&head, "th", c)?.set_attribute("scope", "col").ok()?;
                }
                let body = add(&table, "tbody", "")?;
                for r in &t.rows {
                    let row = add(&body, "tr", "")?;
                    for c in r {
                        add(&row, "td", c)?;
                    }
                }
                if !t.totals.is_empty() {
                    let foot = add(&table, "tfoot", "")?;
                    for r in &t.totals {
                        let row = add(&foot, "tr", "")?;
                        for c in r {
                            add(&row, "td", c)?;
                        }
                    }
                }
            }
            _ => {
                if let Some(cut) = &v.cut {
                    add(&part, "p", cut)?;
                }
            }
        }
        for m in &v.more {
            control(&part, m, None)?;
        }
        if !v.points.is_empty() {
            let g = group(&part, "group", v.points_cut.as_deref().unwrap_or(o.points_label))?;
            for p in &v.points {
                toggle(&g, p)?;
            }
        }
        for c in v.points_more.iter().chain(&v.levels) {
            control(&part, c, None)?;
        }
    }
    if let Some(e) = focused.and_then(|(id, heading)| {
        doc.get_element_by_id(&id)
            .or_else(|| doc.get_element_by_id(&heading))
    }) && let Ok(e) = e.dyn_into::<web_sys::HtmlElement>()
    {
        let _ = e.focus();
    }
    Some(())
}

// ---------------------------------------------------------------------------------------------
// The UI control channel (docs/dev/interface.md, "Control channel in the browser")

/// The page's end of the control channel's relay: requests come over `api/control/events`, run
/// in the window as the desktop's do (`bicraft_ui::control`), and their replies go back to
/// `api/control/reply` with the page token. Only on a page whose server relays them (the
/// `bicraft-control-token` slot).
struct Relay {
    jobs: std::sync::mpsc::SyncSender<Job>,
    token: String,
    root: String,
    cfg: Config,
    waiting: RefCell<Vec<(u64, Ticket)>>,
    ctx: RefCell<Option<egui::Context>>,
    events: RefCell<Option<web_sys::EventSource>>,
    listener: RefCell<Option<Closure<dyn FnMut(web_sys::Event)>>>,
    /// Its stream's place among those of the browser's pages ([`places`]).
    place: RefCell<Option<Place>>,
}

impl Relay {
    fn start(app: &mut App, pathname: &str) -> Option<Rc<Relay>> {
        let cfg = Config::from_meta(meta);
        let token = cfg.control_token.clone()?;
        let (tx, rx) = std::sync::mpsc::sync_channel(bicraft_ui::control::MAX_QUEUED);
        app.control.attach(rx);
        let relay = Rc::new(Relay {
            jobs: tx,
            token,
            root: protocol::api_root(pathname),
            cfg,
            waiting: RefCell::new(Vec::new()),
            ctx: RefCell::new(None),
            events: RefCell::new(None),
            listener: RefCell::new(None),
            place: RefCell::new(None),
        });
        let w = Rc::downgrade(&relay);
        let on_control = Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
            let Some(r) = w.upgrade() else { return };
            let data = e
                .dyn_ref::<web_sys::MessageEvent>()
                .and_then(|m| m.data().as_string())
                .unwrap_or_default();
            r.take(&data);
        });
        *relay.listener.borrow_mut() = Some(on_control);
        let w = Rc::downgrade(&relay);
        spawn_local(async move {
            // its stream holds a connection of the browser as a document's does
            let place = loop {
                match places::take(protocol::CONTROL_PLACES).await {
                    Taken::Place(place) => break Some(place),
                    Taken::NoLocks => break None,
                    Taken::Full => pause(protocol::LOOK_MS).await,
                }
            };
            if let Some(relay) = w.upgrade() {
                relay.place.replace(place);
                relay.listen();
            }
        });
        Some(relay)
    }

    fn listen(&self) {
        let url = protocol::url(&self.root, &Route::ControlEvents, &self.cfg);
        let Ok(es) = web_sys::EventSource::new(&url) else {
            return;
        };
        if let Some(l) = self.listener.borrow().as_ref() {
            let _ = es.add_event_listener_with_callback("control", l.as_ref().unchecked_ref());
        }
        *self.events.borrow_mut() = Some(es);
    }

    /// One relayed request: to the window, or refused at once.
    fn take(self: &Rc<Self>, data: &str) {
        match protocol::control_event(data) {
            Ok((seq, request, doc)) => {
                let id = request.id.clone();
                let (job, ticket) = Job::new(request);
                let job = job.in_doc(doc);
                if self.jobs.try_send(job).is_err() {
                    self.post(
                        seq,
                        bicraft_ui::control::err(&id, "busy: the window has too many requests queued"),
                    );
                    return;
                }
                self.waiting.borrow_mut().push((seq, ticket));
                awake();
                if let Some(ctx) = self.ctx.borrow().as_ref() {
                    ctx.request_repaint();
                }
            }
            Err(Some((seq, reply))) => self.post(seq, reply),
            Err(None) => {}
        }
    }

    /// Posts the replies the window has given (after each frame's logic).
    fn send_replies(self: &Rc<Self>) {
        let done: Vec<(u64, Value)> = {
            let mut w = self.waiting.borrow_mut();
            let mut out = Vec::new();
            w.retain(|(seq, t)| match t.try_take() {
                Some(v) => {
                    out.push((*seq, v));
                    false
                }
                None => true,
            });
            out
        };
        for (seq, v) in done {
            self.post(seq, v);
        }
    }

    fn post(self: &Rc<Self>, seq: u64, reply: Value) {
        let url = protocol::url(&self.root, &Route::ControlReply, &self.cfg);
        let token = self.token.clone();
        spawn_local(async move {
            let body = protocol::control_reply(seq, &reply);
            let _ = fetch(&url, Some((&token, &body)), protocol::limit(&Route::ControlReply)).await;
        });
    }
}
// ---------------------------------------------------------------------------------------------
// The data source

/// The content of `<meta name=…>`.
fn meta(name: &str) -> Option<String> {
    let document = web_sys::window()?.document()?;
    document
        .query_selector(&format!("meta[name=\"{name}\"]"))
        .ok()
        .flatten()?
        .get_attribute("content")
}

struct Browser {
    link: Link,
    /// The view's id and token: the page's, or a document view's once the server opened it.
    cfg: RefCell<Config>,
    /// A document view (a workspace file's tab, docs/dev/browser-app.md, "Document tabs in the browser"): its own
    /// session on the server, its commands at its own MCP endpoint.
    doc: bool,
    /// The workspace file of a document view (empty: the embed page's, which its token names).
    file: String,
    root: String,
    host: String,
    /// The server is asked for the document's view ([`Browser::open_doc`]): what the window asks of it waits
    /// ([`Browser::there`]).
    opening: Cell<bool>,
    st: RefCell<State>,
}

#[derive(Default)]
struct State {
    seq: u64,
    assets: Arc<Assets>,
    refetch: Refetch,
    /// The newest snapshot an event carried inline (fetched otherwise).
    inline: Option<Value>,
    connected: bool,
    stopped: bool,
    events: Option<web_sys::EventSource>,
    /// The embed page's event stream, read with `fetch` (cancelled with it).
    abort: Option<web_sys::AbortController>,
    /// The stream's place among those of the browser's pages ([`places`]).
    place: Option<Place>,
    /// How many times it let go of its stream or asked for a place: a page that waits for one, or looks, since an
    /// earlier time ends.
    connects: u32,
    /// What the page has read ([`protocol::event_at`]), when it looks.
    at: Option<String>,
    /// The commands being asked that the window may stop ([`CallFlags`](bicraft_ui::source::CallFlags)),
    /// by tag: aborting one closes its request, and the server stops it.
    running: Vec<(u64, web_sys::AbortController)>,
    /// The event stream's listeners, kept alive with it.
    listeners: Vec<Closure<dyn FnMut(web_sys::Event)>>,
    failures: u32,
    /// The document waits in a tab behind the one shown: no event stream of its own
    /// ([`Browser::shown`]).
    behind: bool,
    /// Nobody sees the page (its browser tab is behind another, its window is minimized): no event
    /// stream either ([`Browser::seen`]).
    unseen: bool,
    /// How many times it let go of its stream: the touches of an earlier time end.
    times_away: u32,
    /// The server's time before it closes an unused view, in seconds.
    idle_secs: Option<u64>,
    /// The last snapshot had edits that are not saved.
    unsaved: bool,
    /// The server keeps a journal of them.
    recovers: bool,
    /// The caller is a server's reader.
    reader: bool,
    /// The caller's access ended ([`Browser::end`]): nothing is asked of the server any more,
    /// until an embedding page hands the frame a new token ([`Browser::resume`]).
    ended: bool,
    /// The view was opened in place of one the server lost ([`Browser::reopen`]), and nothing of it
    /// has been read yet.
    reopened: bool,
    /// How many times the frame was given another reader's token ([`Browser::change_reader`]): what
    /// was asked for the reader before is dropped when it comes.
    reader_changes: u32,
    /// What the reader does, in its order.
    turns: protocol::Turns,
}

impl State {
    /// Nobody looks at the document: it holds no event stream.
    fn away(&self) -> bool {
        self.behind || self.unseen
    }

    /// Lets go of the event stream, and of its place.
    fn let_go(&mut self) {
        if let Some(es) = self.events.take() {
            es.close();
        }
        if let Some(a) = self.abort.take() {
            a.abort();
        }
        self.place = None;
        self.connects = self.connects.wrapping_add(1);
    }
}

/// How long a page nobody sees keeps its event stream.
const UNSEEN_MS: u32 = 3_000;

struct BrowserDriver(Rc<Browser>);

impl Driver for BrowserDriver {
    fn request(&self, r: Request) {
        let b = Rc::clone(&self.0);
        match r {
            Request::Interact(action) => spawn_local(async move { b.interact(action).await }),
            Request::Command { tag, id, params } => {
                spawn_local(async move { b.command(tag, id, params).await })
            }
            Request::Export { tag, action } => spawn_local(async move { b.export(tag, action).await }),
            Request::ListFiles => spawn_local(async move { b.files().await }),
            Request::EmbedTokens { tag, call } => spawn_local(async move { b.embed(tag, call).await }),
            Request::Reload | Request::Changed => b.changed(None),
            Request::Shown(shown) => b.shown(shown),
            Request::Stop => b.stop(),
        }
    }

    fn cancel(&self, tag: u64) {
        let st = self.0.st.borrow();
        if let Some((_, a)) = st.running.iter().find(|(t, _)| *t == tag) {
            a.abort();
        }
    }
}

/// The `localStorage` key of the UI preferences.
const PREFS_KEY: &str = "bicraft.ui";

/// The browser's preferences: the UI preferences only ([`bicraft_ui::prefs::ui_only`]: theme,
/// zoom, ribbon, tab), in `localStorage` (docs/dev/browser-app.md, "Browser storage"). Every access is
/// wrapped: storage that is blocked, absent or full, or a damaged value, gives the defaults.
struct LocalStore;

impl PrefsStore for LocalStore {
    fn load(&self) -> Value {
        let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
            return Value::Null;
        };
        let text = s.get_item(PREFS_KEY).ok().flatten().unwrap_or_default();
        if text.len() > 64 * 1024 {
            return Value::Null;
        }
        serde_json::from_str::<Value>(&text)
            .map(|v| bicraft_ui::prefs::ui_only(&v))
            .unwrap_or(Value::Null)
    }

    fn save(&self, v: &Value) -> Result<(), String> {
        // never an error for the user: a browser that refuses storage keeps the defaults
        if let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = s.set_item(PREFS_KEY, &bicraft_ui::prefs::ui_only(v).to_string());
        }
        Ok(())
    }
}

/// Gives the page's icons (`<link rel="icon">`, each with its size) the pictures of `logo`.
fn tab_icon(logo: Logo) -> Option<()> {
    let links = web_sys::window()?
        .document()?
        .query_selector_all(r#"link[rel="icon"]"#)
        .ok()?;
    for i in 0..links.length() {
        let link: web_sys::Element = links.item(i)?.dyn_into().ok()?;
        let sizes = link.get_attribute("sizes").unwrap_or_default();
        let px = sizes.split('x').next().and_then(|n| n.parse().ok()).unwrap_or(32);
        let (url, side) = logo.data_url(px)?;
        link.set_attribute("href", &url).ok()?;
        link.set_attribute("sizes", &format!("{side}x{side}")).ok()?;
    }
    Some(())
}

/// The browser's shell: driven sources, the UI preferences in `localStorage`, `document.title`
/// as the title.
fn shell() -> Shell {
    let mut s = Shell::new(Caps::BROWSER, |origin, link| {
        Running::Driven(start_source(origin, link))
    });
    s.set_title = Some(Box::new(|_ctx: &egui::Context, title: &str| {
        if let Some(d) = web_sys::window().and_then(|w| w.document()) {
            d.set_title(title);
        }
    }));
    // (the page comes with the main logo)
    let on_tab = Cell::new(Logo::default());
    s.set_icon = Some(Box::new(move |logo| {
        if on_tab.replace(logo) != logo {
            let _ = tab_icon(logo);
        }
    }));
    s.prefs = Some(Box::new(LocalStore));
    s.full_screen = Some(bicraft_ui::play::FullScreen {
        set: Box::new(|on| {
            let _ = set_full_screen(on);
        }),
        on: Box::new(is_full_screen),
    });
    s.keep_awake = Some(Awake::service());
    // a finger is what the screen is pointed at with first (a phone, a tablet)
    s.touch = web_sys::window()
        .and_then(|w| w.match_media("(pointer: coarse)").ok().flatten())
        .is_some_and(|q| q.matches());
    let still =
        web_sys::window().and_then(|w| w.match_media("(prefers-reduced-motion: reduce)").ok().flatten());
    s.less_motion = Some(Box::new(move || {
        still.as_ref().is_some_and(web_sys::MediaQueryList::matches)
    }));
    s.back = Some(bicraft_ui::phone_visual::Back {
        hold: Box::new(hold_back),
        pressed: Box::new(|| BACK.with(|b| b.replace(false))),
    });
    // the reports a server's reader may open (the home of a phone; a frame shows its own report only)
    if !embedded() {
        s.reports = home();
    }
    // the system's high contrast (Windows contrast themes force colours; others ask for more)
    let queries: Vec<web_sys::MediaQueryList> = web_sys::window()
        .map(|w| {
            ["(forced-colors: active)", "(prefers-contrast: more)"]
                .iter()
                .filter_map(|q| w.match_media(q).ok().flatten())
                .collect()
        })
        .unwrap_or_default();
    s.system_high_contrast = queries.iter().any(web_sys::MediaQueryList::matches);
    // and as it changes while the page is open (read at each frame)
    let mut last = s.system_high_contrast;
    s.system_contrast = Some(Box::new(move || {
        let now = queries.iter().any(web_sys::MediaQueryList::matches);
        (now != last).then(|| {
            last = now;
            now
        })
    }));
    // each workspace file opens in a tab of its own, a document view on the server with its own
    // session (docs/dev/browser-app.md, "Document tabs in the browser"); Open > Browse lists the workspace's files on
    // `bicraft-cli serve`
    s.ws_tabs = true;
    s.workspace = web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .and_then(|p| protocol::workspace_of(&p));
    // exports written in the workspace go to the user through its file route
    if let Some(ws) = s.workspace.clone() {
        let ws2 = ws.clone();
        s.download = Some(Box::new(move |rel: &str| download(&ws, rel)));
        // File › Export › Print: the PDF report.print wrote, printed by the browser
        s.print = Some(Box::new(move |rel: &str| print_pdf(&ws2, rel)));
        // Export data, Export to PDF, Print, Render to PNG, Document the model and Convert: the
        // view's export, downloaded or printed (readers too)
        s.view_exports = true;
        // the status bar's Sign out: the server ends the page's browser login
        // (an embed page has no login to end)
        if !embedded() {
            s.sign_out = Some(Box::new(sign_out));
        }
    } else {
        // `bicraft-cli view` and `mcp --view`: the page follows the file or the agent's session,
        // and its server runs the reader's gestures and exports only (none with `--read-only`)
        let cfg = Config::from_meta(meta);
        s.no_commands = true;
        s.view_only = cfg.interact_token.is_none();
        s.view_exports = !s.view_only;
        if let Some(token) = cfg.open_token.clone() {
            s.open_in_desktop = Some(Box::new(move |slot: OpenSlot| {
                open_in_desktop(cfg.clone(), token.clone(), slot);
            }));
        }
    }
    // characters the bundled faces lack: fonts the server makes from its own
    s.find_faces = Some(bicraft_ui::shell::FindFaces {
        find: Box::new(find_faces),
        on_server: true,
    });
    // the parts left out of the first download: files beside the page's own
    s.load_part = Some(Box::new(load_part));
    // Import a visual from a file: the browser's file input, the file read in the page
    s.upload = Some(Box::new(upload));
    s.now = Some(Box::new(|| {
        let ms = js_sys::Date::now();
        if ms.is_finite() && ms > 0.0 {
            (ms / 1000.0) as u64
        } else {
            0
        }
    }));
    // the browser's time zone: `getTimezoneOffset` is UTC minus local time, in minutes
    s.local_offset = Some(Box::new(|ms: i64| {
        let off = js_sys::Date::new(&wasm_bindgen::JsValue::from_f64(ms as f64)).get_timezone_offset();
        (off.is_finite() && off.abs() <= 24.0 * 60.0).then(|| -(off.round() as i32))
    }));
    // Paste (the button and the menu): the async clipboard API; refused or unavailable, the
    // app uses its in-app clipboard (Ctrl+V reads the page's paste event instead)
    s.read_clipboard = Some(Box::new(|slot: bicraft_ui::canvas::ClipSlot| {
        let Some(w) = web_sys::window() else {
            *slot.borrow_mut() = Some(Err("no window".into()));
            return;
        };
        let promise = w.navigator().clipboard().read_text();
        spawn_local(async move {
            let r = match JsFuture::from(promise).await {
                Ok(v) => v
                    .as_string()
                    .ok_or_else(|| "the clipboard holds no text".to_string()),
                Err(e) => Err(e
                    .as_string()
                    .unwrap_or_else(|| "the clipboard cannot be read".into())),
            };
            *slot.borrow_mut() = Some(r);
        });
    }));
    s
}

/// The dates of the presses, as the browser gives them with its events: noted before the window is given these.
fn watch_hand(window: &web_sys::Window) -> bicraft_ui::press::Hand {
    let hand = bicraft_ui::press::Hand::default();
    let told = hand.clone();
    let on = Closure::<dyn FnMut(web_sys::PointerEvent)>::new(move |e: web_sys::PointerEvent| {
        if e.is_primary() && e.button() == 0 {
            told.moved(bicraft_ui::press::Stamp {
                down: e.type_() == "pointerdown",
                at: e.time_stamp() / 1000.0,
            });
        }
    });
    for name in ["pointerdown", "pointerup"] {
        let _ = window.add_event_listener_with_callback_and_bool(name, on.as_ref().unchecked_ref(), true);
    }
    on.forget();
    hand
}

/// The reports of the page's server, asked with the page's own view; none on `bicraft-cli view`.
fn home() -> Option<bicraft_ui::phone_home::Server> {
    let cfg = Config::from_meta(meta);
    let pathname = web_sys::window()?.location().pathname().ok()?;
    protocol::workspace_of(&pathname)?;
    let view = cfg.view.filter(|_| cfg.interact_token.is_some())?;
    let root = protocol::api_root(&pathname);
    let (view2, root2) = (view.clone(), root.clone());
    Some(bicraft_ui::phone_home::Server {
        list: Box::new(move |names, slot| {
            let url = protocol::reports_url(&root, &view, names);
            spawn_local(async move {
                let answer = match fetch(&url, None, protocol::MAX_REPORTS_BYTES).await {
                    Ok((200, body)) => bicraft_ui::phone_home::List::read(&body),
                    Ok((status, body)) => Err(match bicraft_ui::remote::message(&body) {
                        why if why.trim().is_empty() => Failure::Status(status, why).to_string(),
                        why => why,
                    }),
                    Err(e) => Err(protocol::wording(&e)),
                };
                *slot.borrow_mut() = Some(answer);
            });
        }),
        picture: Box::new(move |name, slot| {
            let url = protocol::report_picture_url(&root2, &view2, name);
            spawn_local(async move {
                let cache = web_sys::RequestCache::Default;
                let png = match fetch_cached(&url, None, protocol::MAX_PICTURE_BYTES, cache).await {
                    Ok((200, png)) => Some(png),
                    _ => None,
                };
                *slot.borrow_mut() = Some(png);
            });
        }),
        address: Box::new(|report| {
            let _ = say_report(report);
        }),
        link: Box::new(|report| {
            let location = web_sys::window()?.location();
            Some(protocol::report_link(
                &location.origin().ok()?,
                &location.pathname().ok()?,
                report,
            ))
        }),
    })
}

/// Names `report` in the page's address, for the page opened again to show it.
fn say_report(report: &str) -> Option<()> {
    let window = web_sys::window()?;
    let location = window.location();
    let search = protocol::with_report(&location.search().ok()?, report);
    let url = format!("{}{search}", location.pathname().ok()?);
    let history = window.history().ok()?;
    history
        .replace_state_with_url(&JsValue::NULL, "", Some(&url))
        .ok()
}

/// `object[key]`, when it is there.
fn member(object: &JsValue, key: &str) -> Option<JsValue> {
    js_sys::Reflect::get(object, &JsValue::from_str(key))
        .ok()
        .filter(|v| !v.is_null() && !v.is_undefined())
}

/// Calls the method `name` of `object`: the promise it gives, its refusal taken in.
fn call(object: &JsValue, name: &str, arg: Option<&str>) -> Option<js_sys::Promise> {
    let f: js_sys::Function = member(object, name)?.dyn_into().ok()?;
    let r = match arg {
        Some(a) => f.call1(object, &JsValue::from_str(a)),
        None => f.call0(object),
    };
    r.ok()?.dyn_into().ok()
}

fn is_full_screen() -> bool {
    let document = web_sys::window().and_then(|w| w.document());
    document.is_some_and(|d| member(&d, "fullscreenElement").is_some())
}

/// The page full screen, or no longer (the Fullscreen API). A browser grants it just after a click or a key
/// only: a loop asked by the address stays in the window it was opened in.
fn set_full_screen(on: bool) -> Option<()> {
    let window = web_sys::window()?;
    let document = window.document()?;
    let asked = if on {
        let activation = member(&window.navigator(), "userActivation");
        if activation.is_some_and(|a| member(&a, "isActive") == Some(JsValue::FALSE)) {
            return None;
        }
        call(&document.document_element()?.into(), "requestFullscreen", None)?
    } else if is_full_screen() {
        call(&document, "exitFullscreen", None)?
    } else {
        return None;
    };
    spawn_local(async move {
        let _ = JsFuture::from(asked).await;
    });
    Some(())
}

/// The screen kept on (the Screen Wake Lock API, <https://www.w3.org/TR/screen-wake-lock/>), where the browser
/// has it: on an address in https or of this computer. The browser takes the lock back when the page is hidden:
/// it is asked again as the page shows.
#[derive(Default)]
struct Awake {
    wanted: Cell<bool>,
    lock: RefCell<Option<JsValue>>,
}

impl Awake {
    fn service() -> bicraft_ui::play::KeepAwake {
        let awake = Rc::new(Awake::default());
        if let Some(document) = web_sys::window().and_then(|w| w.document()) {
            let a = Rc::clone(&awake);
            let shown = Closure::<dyn FnMut()>::new(move || a.ask());
            let _ =
                document.add_event_listener_with_callback("visibilitychange", shown.as_ref().unchecked_ref());
            shown.forget();
        }
        Box::new(move |on| {
            awake.wanted.set(on);
            if on {
                awake.ask();
            } else if let Some(lock) = awake.lock.take() {
                Awake::release(&lock);
            }
        })
    }

    fn release(lock: &JsValue) {
        if let Some(p) = call(lock, "release", None) {
            spawn_local(async move {
                let _ = JsFuture::from(p).await;
            });
        }
    }

    fn ask(self: &Rc<Self>) {
        let held = |l: &JsValue| member(l, "released") == Some(JsValue::FALSE);
        if !self.wanted.get() || self.lock.borrow().as_ref().is_some_and(held) {
            return;
        }
        let Some(window) = web_sys::window() else { return };
        let Some(asked) =
            member(&window.navigator(), "wakeLock").and_then(|w| call(&w, "request", Some("screen")))
        else {
            return;
        };
        let a = Rc::clone(self);
        spawn_local(async move {
            // (refused while the page is hidden, or by a computer short of battery)
            let Ok(lock) = JsFuture::from(asked).await else {
                return;
            };
            if a.wanted.get() {
                if let Some(before) = a.lock.replace(Some(lock)) {
                    Awake::release(&before);
                }
            } else {
                Awake::release(&lock);
            }
        });
    }
}

/// Asks the page's viewer to open the session's saved file with the default application of its
/// computer, with the token its launch gave for that.
fn open_in_desktop(cfg: Config, token: String, slot: OpenSlot) {
    let path = web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .unwrap_or_default();
    let route = Route::OpenInDesktop;
    let url = protocol::url(&protocol::api_root(&path), &route, &cfg);
    spawn_local(async move {
        let r = match fetch(&url, Some((&token, "")), protocol::limit(&route)).await {
            Ok((status, bytes)) => protocol::opened(status, &bytes),
            Err(e) => Err(protocol::wording(&e)),
        };
        *slot.borrow_mut() = Some(r);
    });
}

/// Largest file the browser uploads: its bytes go to the server in base64 inside one MCP
/// request, whose body `bicraft-cli serve` and `bicraft-cli view` cap at 8 MB by default.
const MAX_BROWSER_UPLOAD: usize = 5 << 20;

/// A file upload through a file input (`<input type=file>`): the chosen file is read in the page
/// and put in the slot; past the size limit, the slot says why. A dialog the user closes leaves
/// the slot empty where the browser does not say so; the next upload replaces it.
fn upload(
    lang: bicraft_ui::i18n::Lang,
    _title: &str,
    exts: &[&str],
    max: usize,
    slot: bicraft_ui::shell::UploadSlot,
) {
    use bicraft_ui::shell::Picked;
    let fail = |slot: &bicraft_ui::shell::UploadSlot, why: String| {
        *slot.borrow_mut() = Some(Picked::Failed(why));
    };
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        fail(&slot, "no document".into());
        return;
    };
    let input = match doc
        .create_element("input")
        .ok()
        .and_then(|e| e.dyn_into::<web_sys::HtmlInputElement>().ok())
    {
        Some(i) => i,
        None => {
            fail(&slot, "the page cannot open a file input".into());
            return;
        }
    };
    input.set_type("file");
    let accept: Vec<String> = exts.iter().map(|e| format!(".{e}")).collect();
    input.set_accept(&accept.join(","));
    let cap = max.min(MAX_BROWSER_UPLOAD);
    let picked = input.clone();
    let closed = slot.clone();
    let on_change = Closure::once_into_js(move || {
        let Some(file) = picked.files().and_then(|f| f.get(0)) else {
            *slot.borrow_mut() = Some(Picked::Cancelled);
            return;
        };
        let name = file.name();
        let size = file.size();
        if !size.is_finite() || size > cap as f64 {
            *slot.borrow_mut() = Some(Picked::Failed(format!(
                "{name}: {} ({} MB)",
                lang.t(
                    "the file is larger than the browser's upload limit",
                    "le fichier dépasse la limite d'envoi du navigateur"
                ),
                cap >> 20
            )));
            return;
        }
        let promise = file.array_buffer();
        spawn_local(async move {
            let got = match JsFuture::from(promise).await {
                Ok(buf) => Picked::File {
                    name,
                    bytes: js_sys::Uint8Array::new(&buf).to_vec(),
                },
                Err(e) => Picked::Failed(
                    e.as_string()
                        .unwrap_or_else(|| format!("{name}: the file cannot be read")),
                ),
            };
            *slot.borrow_mut() = Some(got);
        });
    });
    input.set_onchange(Some(on_change.unchecked_ref()));
    // (the browsers that say that the dialog was closed)
    let on_cancel = Closure::once_into_js(move || *closed.borrow_mut() = Some(Picked::Cancelled));
    let _ = input.add_event_listener_with_callback("cancel", on_cancel.unchecked_ref());
    input.click();
}

/// A same-origin request with explicit headers (the MCP endpoint, the file routes).
async fn fetch_with(
    url: &str,
    method: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    limit: u64,
) -> Result<(u16, Vec<u8>), Failure> {
    fetch_until(url, method, headers, body, limit, None).await
}

/// [`fetch_with`], given up (its connection closed) when `signal` is aborted.
async fn fetch_until(
    url: &str,
    method: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    limit: u64,
    signal: Option<&web_sys::AbortSignal>,
) -> Result<(u16, Vec<u8>), Failure> {
    let resp = respond_until(url, method, headers, body, signal).await?;
    Ok((status_of(&resp), whole_body(&resp, limit).await?))
}

/// The answer to a request, its body still to read.
async fn respond_until(
    url: &str,
    method: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
    signal: Option<&web_sys::AbortSignal>,
) -> Result<web_sys::Response, Failure> {
    let window = web_sys::window().ok_or_else(|| Failure::Network("no window".into()))?;
    let init = web_sys::RequestInit::new();
    init.set_cache(web_sys::RequestCache::NoStore);
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    init.set_redirect(web_sys::RequestRedirect::Manual);
    init.set_method(method);
    init.set_signal(signal);
    if let Some(b) = body {
        init.set_body(&JsValue::from_str(b));
    }
    let request = web_sys::Request::new_with_str_and_init(url, &init).map_err(net)?;
    for (k, v) in headers {
        request.headers().set(k, v).map_err(net)?;
    }
    with_bearer(&request.headers()).map_err(net)?;
    JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(net)?
        .dyn_into()
        .map_err(net)
}

/// The status of an answer. The server redirects none of these requests: a redirection comes from a sign-in proxy
/// before it, whose session ran out, and leads to a page to sign in on, often on another site where the
/// browser would let nothing be read. It is a sign-in that ended, not a server out of reach.
fn status_of(resp: &web_sys::Response) -> u16 {
    match resp.type_() {
        web_sys::ResponseType::Opaqueredirect => 401,
        _ => resp.status(),
    }
}

async fn whole_body(resp: &web_sys::Response, limit: u64) -> Result<Vec<u8>, Failure> {
    let buf = JsFuture::from(resp.array_buffer().map_err(net)?)
        .await
        .map_err(net)?;
    let bytes = js_sys::Uint8Array::new(&buf);
    if u64::from(bytes.length()) > limit {
        return Err(Failure::Protocol(format!("answer larger than {limit} bytes")));
    }
    Ok(bytes.to_vec())
}

/// A command's answer, `said` told what the command does while it runs: the server streams both
/// ([`bicraft_ui::remote::doing`]), or gives the answer alone when it refuses the call.
async fn fetch_told(
    url: &str,
    headers: &[(&str, &str)],
    body: &str,
    signal: Option<&web_sys::AbortSignal>,
    said: &dyn Fn(Update),
) -> Result<(u16, Vec<u8>), Failure> {
    use bicraft_ui::remote::{EventReader, MAX_ANSWER_BYTES, Told, doing};
    let resp = respond_until(url, "POST", headers, Some(body), signal).await?;
    let kind = resp
        .headers()
        .get("Content-Type")
        .ok()
        .flatten()
        .unwrap_or_default();
    let stream = resp.body().filter(|_| kind.starts_with("text/event-stream"));
    let Some(stream) = stream else {
        return Ok((status_of(&resp), whole_body(&resp, MAX_ANSWER_BYTES).await?));
    };
    let reader: web_sys::ReadableStreamDefaultReader =
        stream.get_reader().dyn_into().map_err(|e| net(e.into()))?;
    let mut events = EventReader::up_to(usize::try_from(MAX_ANSWER_BYTES).unwrap_or(usize::MAX));
    let ended = || Failure::Network("the answer ended before it was whole".into());
    loop {
        let chunk = JsFuture::from(reader.read()).await.map_err(net)?;
        let of = |key: &str| js_sys::Reflect::get(&chunk, &JsValue::from_str(key)).map_err(net);
        if of("done")?.as_bool().unwrap_or(true) {
            return Err(ended());
        }
        let bytes = js_sys::Uint8Array::new(&of("value")?).to_vec();
        if !events.holds(bytes.len()) {
            return Err(Failure::Protocol(format!(
                "answer larger than {MAX_ANSWER_BYTES} bytes"
            )));
        }
        for (_, data) in events.push(&bytes) {
            match doing(&data) {
                Told::Doing(now) => now.into_iter().for_each(said),
                Told::Answer => return Ok((resp.status(), data.into_bytes())),
            }
        }
    }
}

/// The page's own tab (the page's view, which follows the workspace's session), or a workspace
/// file's tab: a document view the server opens for it first (`POST …/api/session {file}`).
fn start_source(origin: Origin, link: Link) -> Box<dyn Driver> {
    let window = web_sys::window();
    let location = window.as_ref().map(web_sys::Window::location);
    let pathname = location
        .as_ref()
        .and_then(|l| l.pathname().ok())
        .unwrap_or_default();
    let host = location.as_ref().and_then(|l| l.host().ok()).unwrap_or_default();
    let file = match origin {
        Origin::Workspace { file, .. } => Some(file),
        // the embed page's own tab: the document view of its token's file (named by the token)
        _ if protocol::is_embed(&pathname) => Some(String::new()),
        _ => None,
    };
    let b = Rc::new(Browser {
        link: link.with_notice(awake),
        cfg: RefCell::new(if file.is_some() {
            Config::default()
        } else {
            Config::from_meta(meta)
        }),
        doc: file.is_some(),
        file: file.clone().unwrap_or_default(),
        root: protocol::api_root(&pathname),
        host,
        opening: Cell::new(file.is_some()),
        st: RefCell::new(State::default()),
    });
    b.link.send(Update::Status(format!("{}…", b.host)));
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        o.retain(|w| w.strong_count() > 0);
        o.push(Rc::downgrade(&b));
    });
    if embedded() {
        FRAME.with(|f| *f.borrow_mut() = Rc::downgrade(&b));
    }
    match file {
        Some(file) => {
            let d = Rc::clone(&b);
            spawn_local(async move { d.open_doc(file).await });
        }
        None => {
            let search = location.as_ref().and_then(|l| l.search().ok());
            let asked = search.as_deref().and_then(protocol::asked_report);
            let served = protocol::workspace_of(&pathname).is_some();
            match asked.filter(|_| served) {
                // the report the address names, before anything of another one is read
                Some(report) => {
                    let d = Rc::clone(&b);
                    spawn_local(async move {
                        let action = serde_json::json!({"action": "open_report", "report": report});
                        d.clone().interact(action).await;
                        d.changed(None);
                        Browser::connect(&d);
                    });
                }
                None => {
                    b.changed(None);
                    Browser::connect(&b);
                }
            }
        }
    }
    Box::new(BrowserDriver(b))
}

/// A `fetch` on this origin: the status and the body (at most `limit` bytes).
async fn fetch(url: &str, post: Option<(&str, &str)>, limit: u64) -> Result<(u16, Vec<u8>), Failure> {
    fetch_cached(url, post, limit, web_sys::RequestCache::NoStore).await
}

/// A request that did not go through, in the browser's words (without the stack a `JsValue` prints).
fn net(e: JsValue) -> Failure {
    let words = match e.dyn_ref::<js_sys::Error>() {
        Some(error) => String::from(error.message()),
        None => e.as_string().unwrap_or_else(|| format!("{e:?}")),
    };
    Failure::Network(words)
}

/// [`fetch`] with the browser's cache used as `cache` says.
async fn fetch_cached(
    url: &str,
    post: Option<(&str, &str)>,
    limit: u64,
    cache: web_sys::RequestCache,
) -> Result<(u16, Vec<u8>), Failure> {
    let window = web_sys::window().ok_or_else(|| Failure::Network("no window".into()))?;
    let init = web_sys::RequestInit::new();
    init.set_cache(cache);
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    init.set_redirect(web_sys::RequestRedirect::Manual);
    if let Some((_, body)) = post {
        init.set_method("POST");
        init.set_body(&JsValue::from_str(body));
    }
    let request = web_sys::Request::new_with_str_and_init(url, &init).map_err(net)?;
    if let Some((token, _)) = post {
        let h = request.headers();
        h.set("Content-Type", "application/json").map_err(net)?;
        if !token.is_empty() {
            h.set(TOKEN_HEADER, token).map_err(net)?;
        }
    }
    with_bearer(&request.headers()).map_err(net)?;
    let resp: web_sys::Response = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(net)?
        .dyn_into()
        .map_err(net)?;
    let status = status_of(&resp);
    let buf = JsFuture::from(resp.array_buffer().map_err(net)?)
        .await
        .map_err(net)?;
    let bytes = js_sys::Uint8Array::new(&buf);
    if u64::from(bytes.length()) > limit {
        return Err(Failure::Protocol(format!("answer larger than {limit} bytes")));
    }
    Ok((status, bytes.to_vec()))
}

impl Browser {
    fn url(&self, route: &Route<'_>) -> String {
        protocol::url(&self.root, route, &self.cfg.borrow())
    }

    /// Asks the server for this tab's document view on `file`, then reads it as the page's view
    /// is read. A refusal (the server's caps, its memory, a busy workspace) closes the tab with
    /// the message in the tab strip.
    async fn open_doc(self: Rc<Self>, file: String) {
        self.opening.set(true);
        if !Rc::clone(&self).open_view(file).await {
            self.opening.set(false);
        }
    }

    /// [`Browser::open_doc`]; whether it is asked again in a moment.
    async fn open_view(self: Rc<Self>, file: String) -> bool {
        let asked_with = EMBED.with(|e| e.borrow().clone());
        let reader = self.st.borrow().reader_changes;
        // the page's own view names the page that holds this document view (the control channel)
        let url = protocol::session_url(&self.root, Config::from_meta(meta).view.as_deref());
        let answer = if file.is_empty() {
            // the embed page's view: its token names the file
            if !embedded() {
                self.link.send(Update::Error(
                    "this embed page has no embed token: open it with #token=… in its address".into(),
                ));
                return false;
            }
            match first::session().await {
                Some(answer) => Ok(answer),
                None => fetch_with(&url, "POST", &[], None, 1 << 20).await,
            }
        } else {
            let body = protocol::session_body(&file);
            fetch_with(
                &url,
                "POST",
                &[("Content-Type", "application/json")],
                Some(&body),
                1 << 20,
            )
            .await
        };
        // a frame has no tab to close and no one to open it again: what may pass is asked again. So it is for
        // a tab whose view the server lost: the file is shown already
        let again = self.st.borrow().reopened;
        let passing = match &answer {
            Ok((status, _)) => embedded() && protocol::may_pass(*status),
            Err(_) => embedded() || again,
        };
        let r = match answer {
            Ok((status, bytes)) => protocol::read_session(status, &bytes),
            Err(e) => Err(protocol::Refusal::Error(protocol::wording(&e))),
        };
        if self.st.borrow().stopped {
            // the tab closed meanwhile: its view goes too
            if let Ok(d) = &r
                && let Some(url) = protocol::close_url(&self.root, &d.cfg)
            {
                close_now(&url, d.cfg.interact_token.as_deref().unwrap_or_default());
            }
            return false;
        }
        // the report opens for another reader meanwhile
        if self.st.borrow().reader_changes != reader {
            return true;
        }
        match r {
            Ok(d) => {
                HELD.with(|h| h.borrow_mut().hold(&self.root, &d.cfg));
                *self.cfg.borrow_mut() = d.cfg;
                self.opening.set(false);
                self.st.borrow_mut().reader = d.access == "reader";
                self.link.send(Update::Connected { access: d.access });
                if embedded() {
                    // (a frame's first view: nothing was done yet)
                    self.act_again().await;
                    if self.st.borrow().reader_changes != reader {
                        return true;
                    }
                }
                self.changed(None);
                Browser::connect(&self);
            }
            Err(protocol::Refusal::Limit(why) | protocol::Refusal::Error(why)) if passing => {
                self.link.send(Update::Error(format!("{}: {why}", self.host)));
                let wait = self.waits();
                let b = Rc::clone(&self);
                after(wait, move || {
                    if b.st.borrow().reader_changes == reader {
                        spawn_local(async move { b.open_doc(file).await });
                    }
                });
                return true;
            }
            Err(protocol::Refusal::Limit(why)) => self.link.send(Update::Refused(why)),
            Err(protocol::Refusal::Unauthorized) if embedded() => {
                self.end();
                // renewed while this was asked
                if EMBED.with(|e| *e.borrow() != asked_with) {
                    spawn_local(self.resume());
                }
            }
            Err(protocol::Refusal::Unauthorized) => {
                let why = protocol::wording(&Failure::Unauthorized);
                self.link.send(Update::Error(format!("{}: {why}", self.host)));
            }
            Err(protocol::Refusal::Error(why)) => {
                self.link.send(Update::Error(format!("{}: {why}", self.host)));
            }
        }
        false
    }

    /// Waits until the document has its view on the server: a command sent without one would go to the
    /// workspace's own session, which may have another file open. `edits`: what is asked changes the file or
    /// saves it. Then it is refused where the view that is gone held edits not saved: the new one is the file
    /// as it was saved, and offers them.
    async fn there(&self, edits: bool) -> Result<(), String> {
        if !self.doc {
            return Ok(());
        }
        // (until the new view is read, the window shows what the one before held)
        let unsaved = {
            let st = self.st.borrow();
            st.unsaved && (st.reopened || self.cfg.borrow().view.is_none())
        };
        let mut left = protocol::OPENING_WAIT_MS;
        while self.opening.get() && self.cfg.borrow().view.is_none() && left > 0 {
            pause(protocol::OPENING_LOOK_MS).await;
            left = left.saturating_sub(protocol::OPENING_LOOK_MS);
        }
        let there = self.cfg.borrow().view.is_some();
        protocol::asked_while_opening(there, edits && unsaved)
    }

    fn opens_again(&self) -> bool {
        let st = self.st.borrow();
        protocol::opens_again(st.unsaved, st.recovers)
    }

    /// The document has no view yet, or no longer: nothing to ask of one.
    fn opening(&self) -> bool {
        self.cfg.borrow().view.is_none() && (embedded() || (self.doc && self.opening.get()))
    }

    /// The delay before the next try, longer after each failure; the window counts it down.
    fn waits(&self) -> u32 {
        let mut st = self.st.borrow_mut();
        let wait = protocol::backoff_ms(st.failures);
        st.failures = st.failures.saturating_add(1);
        self.link.send(Update::Offline {
            wait_ms: u64::from(wait),
        });
        wait
    }

    /// Something changed (an event, a reload, an answered click): fetch the snapshot, once for a
    /// burst.
    fn changed(self: &Rc<Self>, inline: Option<Value>) {
        let start = {
            let mut st = self.st.borrow_mut();
            if st.stopped || st.ended || self.opening() {
                return;
            }
            if inline.is_some() {
                st.inline = inline;
            }
            st.refetch.want()
        };
        if start {
            let b = Rc::clone(self);
            spawn_local(async move { b.refresh_loop().await });
        }
    }

    /// The caller's access has ended: the streams close, no request follows, what was read is
    /// dropped and the window says so.
    fn end(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.ended = true;
            st.connected = false;
            st.inline = None;
            st.assets = Arc::default();
            st.let_go();
        }
        first::drop_picture();
        self.link.send(Update::Ended);
    }

    /// A renewed embed token after the access ended: the frame's view again when the server
    /// still has it (its page, slicers and selections), else a new one (a revocation closed it).
    async fn resume(self: Rc<Self>) {
        {
            let mut st = self.st.borrow_mut();
            if !st.ended || st.stopped {
                return;
            }
            st.ended = false;
            st.failures = 0;
            st.refetch = Refetch::default();
        }
        let kept = if self.cfg.borrow().view.is_some() {
            let route = Route::State;
            match fetch(&self.url(&route), None, protocol::limit(&route)).await {
                Ok((status, body)) => !matches!(protocol::read_state(status, &body), Err(Failure::ViewGone)),
                Err(_) => true,
            }
        } else {
            false
        };
        if kept {
            self.changed(None);
            Browser::connect(&self);
        } else {
            *self.cfg.borrow_mut() = Config::default();
            self.open_doc(String::new()).await;
        }
    }

    /// The server lost this view (a restart, a workspace that slept, the place of an unused view
    /// given to another): a new one on the same file. A frame's reader has no page to reload, and
    /// its token has left the frame's address.
    async fn reopen(self: Rc<Self>) {
        {
            let mut st = self.st.borrow_mut();
            st.reopened = true;
            st.refetch = Refetch::default();
            st.let_go();
        }
        // the view that is gone is no longer one to close with the page
        let _ = HELD.with(|h| h.borrow_mut().release(&self.root, &self.cfg.borrow()));
        *self.cfg.borrow_mut() = Config::default();
        let file = self.file.clone();
        self.open_doc(file).await;
    }

    /// The frame has the token of another reader (other roles, another user): what the first one
    /// read leaves the window at once, and the report opens again for the new one, on the page
    /// shown. `EMBED` holds the new token already.
    async fn change_reader(self: Rc<Self>) {
        if self.st.borrow().stopped {
            return;
        }
        self.end();
        {
            let mut st = self.st.borrow_mut();
            st.ended = false;
            st.failures = 0;
            st.reader_changes = st.reader_changes.wrapping_add(1);
            st.turns.forget();
        }
        // in the same frame as the end: the window waits for the report, and says nothing ended
        let access = "reader".to_string();
        self.link.send(Update::Connected { access });
        self.reopen().await;
    }

    async fn refresh_loop(self: Rc<Self>) {
        let reader = self.st.borrow().reader_changes;
        loop {
            let token = EMBED.with(|e| e.borrow().clone());
            let inline = self.st.borrow_mut().inline.take();
            let r = match inline {
                Some(snap) => Ok(snap),
                None => {
                    let route = Route::State;
                    // (the first one may have come with the picture of the page)
                    let first = if self.doc && !embedded() {
                        None
                    } else {
                        // (an embed token's language goes before the one asked in: it is the answer's)
                        let asked = match token_language() {
                            Some(_) => None,
                            None => LANGUAGE.with(|l| l.borrow().clone()),
                        };
                        first::state(asked.as_deref()).await
                    };
                    match first {
                        Some(body) => protocol::read_state(200, &body),
                        None => match fetch(&self.url(&route), None, protocol::limit(&route)).await {
                            Ok((status, body)) => protocol::read_state(status, &body),
                            Err(e) => Err(e),
                        },
                    }
                }
            };
            if self.st.borrow().reader_changes != reader {
                return;
            }
            match r {
                Ok(snap) => self.publish(snap).await,
                // refused with a token the embedding page renewed meanwhile: asked again
                Err(Failure::Unauthorized) if EMBED.with(|e| *e.borrow() != token) => continue,
                Err(e) if protocol::access_ended(&e, embedded() || self.st.borrow().reader) => {
                    self.end();
                    return;
                }
                // (a new view lost before anything of it was read is an error, not asked for again)
                // (edits not saved are offered with the file, or went with the view: a tab says so then)
                Err(Failure::ViewGone)
                    if (embedded() || (self.doc && self.opens_again())) && !self.st.borrow().reopened =>
                {
                    spawn_local(self.reopen());
                    return;
                }
                Err(e) => {
                    self.st.borrow_mut().connected = false;
                    self.link
                        .send(Update::Error(format!("{}: {}", self.host, protocol::wording(&e))));
                }
            }
            let again = {
                let mut st = self.st.borrow_mut();
                st.reader_changes == reader && !st.stopped && st.refetch.done()
            };
            if !again {
                return;
            }
        }
    }

    /// Fetches the images the snapshot needs (keeping the ones already here) and hands it over.
    async fn publish(&self, snap: Value) {
        let reader = self.st.borrow().reader_changes;
        let old = Arc::clone(&self.st.borrow().assets);
        let mut assets: Assets = HashMap::new();
        let mut with: HashMap<String, Vec<u8>> = if self.doc && !embedded() {
            HashMap::new()
        } else {
            first::images().await.into_iter().collect()
        };
        // (all asked at once: each waits for the network as long as the one before)
        let mut asked = Vec::new();
        for id in asset_ids(&snap) {
            if let Some(b) = old.get(&id) {
                assets.insert(id, Arc::clone(b));
            } else if let Some(b) = with.remove(&id) {
                assets.insert(id, Arc::from(b));
            } else {
                let url = self.url(&Route::Asset(&id));
                let limit = protocol::limit(&Route::Asset(&id));
                let got: Rc<RefCell<Option<Vec<u8>>>> = Rc::default();
                let to = Rc::clone(&got);
                let done = wasm_bindgen_futures::future_to_promise(async move {
                    // an image that cannot be read is drawn as missing, like the viewer's broken image
                    if let Ok((200, bytes)) = fetch(&url, None, limit).await {
                        to.replace(Some(bytes));
                    }
                    Ok(JsValue::NULL)
                });
                asked.push((id, done, got));
            }
        }
        for (id, done, got) in asked {
            let _ = JsFuture::from(done).await;
            if let Some(bytes) = got.take() {
                assets.insert(id, Arc::from(bytes));
            }
        }
        if self.st.borrow().reader_changes != reader {
            return;
        }
        let assets = Arc::new(assets);
        let (seq, first) = {
            let mut st = self.st.borrow_mut();
            st.unsaved = protocol::unsaved(&snap);
            st.recovers = protocol::recovers(&snap);
            st.seq = st.seq.saturating_add(1);
            st.assets = Arc::clone(&assets);
            let first = !st.connected;
            st.connected = true;
            (st.seq, first)
        };
        if first && let Some(access) = protocol::role(&snap) {
            self.st.borrow_mut().reader = access == "reader";
            self.link.send(Update::Connected { access });
        }
        if first {
            self.st.borrow_mut().idle_secs = protocol::view_idle_secs(&snap);
        }
        if first && let Some(views_per_user) = protocol::views_per_user(&snap) {
            self.link.send(Update::Limits { views_per_user });
        }
        if std::mem::take(&mut self.st.borrow_mut().reopened) {
            self.link.send(Update::Reopened);
        }
        self.link.send(Update::Snapshot(Loaded {
            snap: Arc::new(snap),
            assets,
            seq,
        }));
        self.link.send(Update::Status(String::new()));
    }

    /// Sends the reader's `action` once those before it are answered.
    async fn interact(self: Rc<Self>, action: Value) {
        if self.st.borrow_mut().turns.add(action) {
            self.send_waiting().await;
        }
    }

    async fn send_waiting(self: &Rc<Self>) {
        loop {
            let next = self.st.borrow_mut().turns.take_next();
            let Some(action) = next else { return };
            if !Rc::clone(self).interact_now(action).await {
                return;
            }
        }
    }

    /// The actions of a frame's reader again, in the view opened in place of the one the server lost; then
    /// what they did meanwhile.
    async fn act_again(self: &Rc<Self>) {
        let reader = self.st.borrow().reader_changes;
        let done = self.st.borrow_mut().turns.again();
        let token = self.cfg.borrow().interact_token.clone().unwrap_or_default();
        let route = Route::Interact;
        for action in done {
            let body = action.to_string();
            // (one the report no longer takes is left out)
            let _ = fetch(&self.url(&route), Some((&token, &body)), protocol::limit(&route)).await;
            if self.st.borrow().reader_changes != reader {
                return;
            }
        }
        let b = Rc::clone(self);
        spawn_local(async move { b.send_waiting().await });
    }

    /// Sends `action`; `false` when what waits has to wait for a new view.
    async fn interact_now(self: Rc<Self>, action: Value) -> bool {
        // (a frame's actions wait in their own order)
        if !embedded()
            && let Err(why) = self.there(false).await
        {
            self.link.send(Update::Interacted(Err(why)));
            return true;
        }
        let token = self.cfg.borrow().interact_token.clone();
        let Some(token) = token else {
            self.link.send(Update::Interacted(Err(
                "this viewer is read-only (started with --read-only)".into(),
            )));
            return true;
        };
        let reader = self.st.borrow().reader_changes;
        let route = Route::Interact;
        let body = action.to_string();
        let (r, refused) =
            match fetch(&self.url(&route), Some((&token, &body)), protocol::limit(&route)).await {
                Ok((status, bytes)) => (protocol::read_interaction(status, &bytes), status == 401),
                Err(e) => (Err(protocol::wording(&e)), false),
            };
        if self.st.borrow().reader_changes != reader {
            return true;
        }
        // the server lost the view of a frame: the action goes to the new one, which the snapshot asks for
        if embedded() && r.as_ref().is_err_and(|e| *e == Failure::ViewGone.to_string()) {
            self.st.borrow_mut().turns.lost(action);
            self.changed(None);
            return false;
        }
        if let Ok(v) = &r {
            self.st.borrow_mut().turns.answered(&action, v);
        }
        // refused credentials too: the snapshot asked again says whether the access ended
        if r.is_ok() || refused {
            self.changed(None);
        }
        self.link.send(Update::Interacted(r));
        true
    }

    /// A viewer export of this tab's view (docs/dev/server-mode.md, "Exports from the viewer"),
    /// answered as the command `tag`: the server runs it under the view's own state and offers
    /// the file, which is fetched with the view's token and saved by the browser (a Print's
    /// PDF is printed from a hidden frame); nothing is written in the workspace.
    async fn export(self: Rc<Self>, tag: u64, action: Value) {
        // (the status bar's Stop aborts it, which stops the server: [`Driver::cancel`])
        let abort = web_sys::AbortController::new().ok();
        let signal = abort.as_ref().map(web_sys::AbortController::signal);
        if let Some(a) = abort {
            self.st.borrow_mut().running.push((tag, a));
        }
        let result = self.export_file(&action, signal.as_ref()).await;
        self.st.borrow_mut().running.retain(|(t, _)| *t != tag);
        let raised = self
            .link
            .calls
            .flag(tag)
            .is_some_and(|f| f.load(std::sync::atomic::Ordering::SeqCst));
        self.link.calls.done(tag);
        let result = result.map_err(|e| match raised {
            true => bicraft_ui::dax_query::CANCELLED.to_string(),
            false => e,
        });
        self.link.send(Update::Ran { tag, result });
    }

    async fn export_file(
        &self,
        action: &Value,
        signal: Option<&web_sys::AbortSignal>,
    ) -> Result<Value, String> {
        self.there(false).await?;
        let token = self.cfg.borrow().interact_token.clone();
        let token = token.ok_or("this viewer is read-only (started with --read-only)")?;
        let route = Route::Interact;
        let body = action.to_string();
        let headers = [
            ("Content-Type", "application/json"),
            (TOKEN_HEADER, token.as_str()),
        ];
        let (url, limit) = (self.url(&route), protocol::limit(&route));
        let result = match fetch_until(&url, "POST", &headers, Some(&body), limit, signal).await {
            Ok((status, bytes)) => protocol::read_interaction(status, &bytes)?,
            Err(e) => return Err(protocol::wording(&e)),
        };
        let (id, name) = protocol::offered(&result).ok_or("the server offered no file for this export")?;
        let route = Route::Download(&id);
        let headers = [(TOKEN_HEADER, token.as_str())];
        let (url, limit) = (self.url(&route), protocol::limit(&route));
        let bytes = match fetch_until(&url, "GET", &headers, None, limit, signal).await {
            Ok((200, bytes)) => bytes,
            Ok((status, bytes)) => {
                return Err(Failure::Status(status, bicraft_ui::remote::message(&bytes)).to_string());
            }
            Err(e) => return Err(protocol::wording(&e)),
        };
        // a Print: the PDF printed from a hidden frame, downloaded when it cannot be
        let mut result = result;
        if action.get("action").and_then(Value::as_str) == Some("print") && print_bytes(&bytes).await {
            if let Some(o) = result.as_object_mut() {
                o.insert("printed".into(), Value::Bool(true));
            }
            return Ok(result);
        }
        save_bytes(&bytes, &name).ok_or("the browser could not save the file")?;
        Ok(result)
    }

    /// `/w/<id>` of the page's workspace (`bicraft-cli serve` only).
    fn workspace_root(&self) -> Option<String> {
        self.workspace().map(|ws| format!("/w/{ws}"))
    }

    /// The page's workspace id (`bicraft-cli serve` only).
    fn workspace(&self) -> Option<String> {
        let path = web_sys::window()?.location().pathname().ok()?;
        protocol::workspace_of(&path)
    }

    /// An engine command on the workspace's session through its MCP endpoint (`run_command`), with
    /// the browser's own credentials (the auth proxy's); `bicraft-cli view` has none.
    async fn command(self: Rc<Self>, tag: u64, id: String, params: Value) {
        if let Err(why) = self.there(protocol::edits(&id)).await {
            self.link.calls.done(tag);
            self.link.send(Update::Ran {
                tag,
                result: Err(why),
            });
            return;
        }
        // a read under this tab's own view (a window of a visual's rows, See records): through
        // the view, under the reader's own slicers and selections, not the session's (#35); it
        // changes nothing, so nothing is fetched again. A frame's token opens its view only, never
        // the MCP endpoint a document's commands go to
        let token = self.cfg.borrow().interact_token.clone();
        if (!self.doc || embedded())
            && let Some(token) = token
            && let Some((action, key)) = bicraft_ui::remote::view_read(&id, &params)
        {
            let route = Route::Interact;
            let body = action.to_string();
            let result = match fetch(
                &self.url(&route),
                Some((&token, &body)),
                bicraft_ui::remote::MAX_ANSWER_BYTES,
            )
            .await
            {
                Ok((status, bytes)) => protocol::read_interaction(status, &bytes)
                    .map(|r| r.get(key).cloned().unwrap_or(Value::Null)),
                Err(e) => Err(protocol::wording(&e)),
            };
            self.link.send(Update::Ran { tag, result });
            return;
        }
        let result = match self.workspace() {
            None => Err(
                "this page runs no commands (bicraft-cli view): use the desktop app, the CLI or bicraft-cli serve"
                    .to_string(),
            ),
            Some(ws) => {
                // a document view's commands run on its own session, with its token
                let (vid, token) = {
                    let cfg = self.cfg.borrow();
                    (cfg.view.clone(), cfg.interact_token.clone().unwrap_or_default())
                };
                let url = protocol::mcp_url(&ws, if self.doc { vid.as_deref() } else { None });
                let mut headers: Vec<(&str, &str)> = bicraft_ui::remote::COMMAND_HEADERS.to_vec();
                if self.doc {
                    headers.push((TOKEN_HEADER, &token));
                }
                // a command the window may stop: its flag raised before it is asked, nothing is
                // asked; raised later, the request is aborted ([`Driver::cancel`])
                let flag = self.link.calls.flag(tag);
                let raised = || {
                    flag.as_ref()
                        .is_some_and(|f| f.load(std::sync::atomic::Ordering::SeqCst))
                };
                let abort = flag.as_ref().and_then(|_| web_sys::AbortController::new().ok());
                let signal = abort.as_ref().map(web_sys::AbortController::signal);
                if let Some(a) = abort {
                    self.st.borrow_mut().running.push((tag, a));
                }
                // such a command may be long: it says how far it is
                let body = match flag {
                    Some(_) => bicraft_ui::remote::command_body_told(&id, &params),
                    None => bicraft_ui::remote::command_body(&id, &params),
                };
                if flag.is_some() {
                    headers.retain(|(k, _)| *k != "Accept");
                    headers.push(("Accept", bicraft_ui::remote::TOLD_ACCEPT));
                }
                let answer = if raised() {
                    Err(bicraft_ui::dax_query::CANCELLED.to_string())
                } else {
                    let said = |now: Update| self.link.send(now);
                    match fetch_told(&url, &headers, &body, signal.as_ref(), &said).await {
                        Ok((status, bytes)) => {
                            // (its view is gone: the snapshot asked for opens another)
                            if self.doc && status == 404 {
                                self.changed(None);
                            }
                            bicraft_ui::remote::command_answer(status, &bytes)
                        }
                        Err(_) if raised() => Err(bicraft_ui::dax_query::CANCELLED.to_string()),
                        Err(e) => {
                            let said = protocol::wording(&e);
                            Err(bicraft_ui::remote::command_failure(&id, &e, said))
                        }
                    }
                };
                self.st.borrow_mut().running.retain(|(t, _)| *t != tag);
                self.link.calls.done(tag);
                answer
            }
        };
        if result.is_ok() {
            // Visual text language: the reader's choice for this page, whose words the server writes
            if id == "view.set_language"
                && let Some(tag) = params.get("ui_language").and_then(Value::as_str)
            {
                say_language(tag);
            }
            // (the snapshot that says so may never come: the view can be lost first)
            if self.doc && protocol::leaves_unsaved(&id) {
                self.st.borrow_mut().unsaved = true;
            }
            self.changed(None);
        }
        self.link.send(Update::Ran { tag, result });
    }

    /// An owner's embed tokens call (docs/dev/embedding.md, "The owner's screen"), signed with this
    /// view and its token.
    async fn embed(self: Rc<Self>, tag: u64, call: EmbedCall) {
        if let Err(why) = self.there(false).await {
            self.link.send(Update::Ran {
                tag,
                result: Err(why),
            });
            return;
        }
        let (view, token) = {
            let cfg = self.cfg.borrow();
            (cfg.view.clone(), cfg.interact_token.clone())
        };
        let result = match (self.workspace(), view, token) {
            (Some(_), Some(view), Some(token)) => {
                let (route, body) = bicraft_ui::remote::embed_request(&call);
                let url = format!("{}{route}?v={view}", self.root);
                let limit = bicraft_ui::remote::MAX_EMBED_BYTES;
                let answer = match &body {
                    Some(body) => fetch(&url, Some((&token, body)), limit).await,
                    None => fetch_with(&url, "GET", &[(TOKEN_HEADER, &token)], None, limit).await,
                };
                match answer {
                    Ok((status, bytes)) => bicraft_ui::remote::embed_answer(status, &bytes),
                    Err(e) => Err(protocol::wording(&e)),
                }
            }
            _ => Err("this page has no server view".to_string()),
        };
        self.link.send(Update::Ran { tag, result });
    }

    /// The workspace's files (`GET /w/<id>/files/`).
    async fn files(self: Rc<Self>) {
        let r = match self.workspace_root() {
            None => Err("this page has no server workspace (bicraft-cli view)".to_string()),
            Some(root) => {
                let url = format!("{root}/files/");
                match fetch_with(&url, "GET", &[("Accept", "application/json")], None, 32 << 20).await {
                    Ok((status, bytes)) => bicraft_ui::remote::classify(status, &bytes, false)
                        .map_err(|e| protocol::wording(&e))
                        .and_then(|()| bicraft_ui::remote::read_files(&bytes)),
                    Err(e) => Err(protocol::wording(&e)),
                }
            }
        };
        self.link.send(Update::Files(r));
    }

    /// Opens the event stream once it has a place among those of the browser's pages; without one, the page
    /// looks now and then ([`Browser::look`]).
    fn connect(b: &Rc<Self>) {
        let turn = {
            let mut st = b.st.borrow_mut();
            if st.stopped || st.ended || st.away() || b.opening() {
                return;
            }
            // one stream at a time (a renewed token may connect before a retry's turn)
            st.let_go();
            st.connects
        };
        let w = Rc::downgrade(b);
        spawn_local(async move {
            let taken = places::take(protocol::PLACES).await;
            let Some(b) = w.upgrade() else { return };
            // (it let go meanwhile: so does the place)
            if b.st.borrow().connects != turn {
                return;
            }
            match taken {
                Taken::Place(place) => b.st.borrow_mut().place = Some(place),
                Taken::NoLocks => {}
                Taken::Full => return b.look_later(protocol::LOOK_MS),
            }
            b.st.borrow_mut().at = None;
            Browser::open_stream(&b);
        });
    }

    /// After `wait`, looks whether there is something new, and for a place.
    fn look_later(self: &Rc<Self>, wait: u32) {
        let turn = self.st.borrow().connects;
        let w = Rc::downgrade(self);
        after(wait, move || {
            let Some(b) = w.upgrade() else { return };
            if b.st.borrow().connects == turn {
                spawn_local(async move { b.look(turn).await });
            }
        });
    }

    /// The first word of the server on a stream, which says whether the page has the newest state: as much as
    /// a stream would tell, a moment later, and no connection in between.
    async fn look(self: Rc<Self>, turn: u32) {
        let said = self.first_word().await;
        if self.st.borrow().connects != turn {
            return;
        }
        let Some(data) = said else {
            // (what it is, the snapshot tells)
            self.changed(None);
            let wait = self.waits();
            return self.look_later(wait);
        };
        let at = protocol::event_at(&data);
        let news = {
            let mut st = self.st.borrow_mut();
            st.failures = 0;
            let news = at.is_none() || at != st.at || !st.connected;
            st.at = at;
            news
        };
        if news {
            self.changed(protocol::inline_snapshot(&data));
        }
        Browser::tell_behind(&data);
        Browser::connect(&self);
    }

    /// Opens the event stream; on an error it is closed and opened again after a back-off.
    fn open_stream(b: &Rc<Self>) {
        if embedded() {
            Browser::stream(b);
            return;
        }
        let Ok(es) = web_sys::EventSource::new(&b.url(&Route::Events)) else {
            Browser::retry(b);
            return;
        };
        let on_snapshot = {
            let w = Rc::downgrade(b);
            Closure::<dyn FnMut(web_sys::Event)>::new(move |e: web_sys::Event| {
                let Some(b) = w.upgrade() else { return };
                let data = e
                    .dyn_ref::<web_sys::MessageEvent>()
                    .and_then(|m| m.data().as_string())
                    .unwrap_or_default();
                b.changed(protocol::inline_snapshot(&data));
                Browser::tell_behind(&data);
            })
        };
        let on_open = {
            let w = Rc::downgrade(b);
            Closure::<dyn FnMut(web_sys::Event)>::new(move |_e: web_sys::Event| {
                if let Some(b) = w.upgrade() {
                    b.st.borrow_mut().failures = 0;
                }
            })
        };
        let on_error = {
            let w = Rc::downgrade(b);
            Closure::<dyn FnMut(web_sys::Event)>::new(move |_e: web_sys::Event| {
                if let Some(b) = w.upgrade() {
                    Browser::retry(&b);
                }
            })
        };
        let _ = es.add_event_listener_with_callback("snapshot", on_snapshot.as_ref().unchecked_ref());
        let _ = es.add_event_listener_with_callback("open", on_open.as_ref().unchecked_ref());
        let _ = es.add_event_listener_with_callback("error", on_error.as_ref().unchecked_ref());
        let mut st = b.st.borrow_mut();
        st.events = Some(es);
        st.listeners = vec![on_snapshot, on_open, on_error];
    }

    /// The sources of the window's documents.
    fn all() -> Vec<Rc<Browser>> {
        OPEN.with(|o| o.borrow().iter().filter_map(std::rc::Weak::upgrade).collect())
    }

    /// Tells the sources when the page is seen, and no longer. It keeps its streams for a moment after it
    /// is left: somebody who looks at another tab and comes back finds the page as it was.
    fn watch_sight(document: &web_sys::Document) {
        let d = document.clone();
        let changed = Closure::<dyn FnMut()>::new(move || {
            let hidden = |d: &web_sys::Document| d.visibility_state() == web_sys::VisibilityState::Hidden;
            if hidden(&d) {
                let d = d.clone();
                after(UNSEEN_MS, move || {
                    if hidden(&d) {
                        Browser::all().iter().for_each(|b| b.seen(false));
                    }
                });
            } else {
                Browser::all().iter().for_each(|b| b.seen(true));
            }
        });
        let _ =
            document.add_event_listener_with_callback("visibilitychange", changed.as_ref().unchecked_ref());
        // (a page opened behind another is told nothing)
        let _ = changed
            .as_ref()
            .unchecked_ref::<js_sys::Function>()
            .call0(&JsValue::NULL);
        changed.forget();
    }

    /// An event of the shown document's stream says what is new for the others: those it names are read
    /// again in their tabs.
    fn tell_behind(data: &str) {
        let named = protocol::views_behind(data);
        if named.is_empty() {
            return;
        }
        for b in Browser::all() {
            let hears =
                b.st.borrow().away() && b.cfg.borrow().view.as_ref().is_some_and(|v| named.contains(v));
            if hears {
                b.changed(None);
            }
        }
    }

    /// The document came to the front of the window, or went behind another. A browser opens six
    /// connections to a server over HTTP/1.1, every page together, and an event stream holds one:
    /// with five files open none was left for a request, and the page waited for ever. So the
    /// document shown alone has its stream; the others are read again when they come back, and
    /// say now and then that they are still open, for the server not to close their views.
    fn shown(self: &Rc<Self>, shown: bool) {
        if !embedded() {
            self.goes(|st| st.behind = !shown);
        }
    }

    /// The page came to somebody's sight, or left it. The browser's six connections are for all the
    /// pages of the server: with six of them open, the streams of those nobody looks at left none for
    /// the seventh, nor for a request of the page in use.
    fn seen(self: &Rc<Self>, seen: bool) {
        self.goes(|st| st.unseen = !seen);
    }

    /// Lets go of the event stream as the document goes away (`how` says that it is behind, or
    /// unseen), and takes one as it is back.
    fn goes(self: &Rc<Self>, how: impl FnOnce(&mut State)) {
        let (away, times) = {
            let mut st = self.st.borrow_mut();
            let before = st.away();
            how(&mut st);
            if st.stopped || st.away() == before {
                return;
            }
            if st.away() {
                st.times_away = st.times_away.wrapping_add(1);
                st.let_go();
            }
            (st.away(), st.times_away)
        };
        if away {
            self.touch_later(times);
        // (one whose view is not open yet does both once it is, `open_doc`)
        } else if !self.doc || self.cfg.borrow().view.is_some() {
            self.changed(None);
            // its stream once it stays: somebody going through their tabs opens none, which
            // the server would count for a while after they are closed
            let w = Rc::downgrade(self);
            after(400, move || {
                if let Some(b) = w.upgrade()
                    && b.st.borrow().times_away == times
                {
                    Browser::connect(&b);
                }
            });
        }
    }

    /// While the document stays away (since the time `times`): its event stream opened for a
    /// moment now and then, which counts as a use of its view and evaluates nothing.
    fn touch_later(self: &Rc<Self>, times: u32) {
        let idle = self.st.borrow().idle_secs.unwrap_or(1800);
        let w = Rc::downgrade(self);
        after(protocol::touch_ms(idle), move || {
            let Some(b) = w.upgrade() else { return };
            {
                let st = b.st.borrow();
                if st.stopped || st.ended || !st.away() || st.times_away != times {
                    return;
                }
            }
            if !b.doc || b.cfg.borrow().view.is_some() {
                b.touch();
            }
            b.touch_later(times);
        });
    }

    /// Opens the event stream until the first word of the server, or its absence.
    fn touch(self: &Rc<Self>) {
        let b = Rc::clone(self);
        spawn_local(async move {
            let _ = b.first_word().await;
        });
    }

    /// The first `snapshot` event of an event stream opened for it and closed with it.
    async fn first_word(&self) -> Option<String> {
        let url = self.url(&Route::Events);
        if embedded() {
            // (its token goes in a header, which `EventSource` sends none of)
            let abort = web_sys::AbortController::new().ok()?;
            let first = RefCell::new(None);
            let heard = |name: &str, data: String| {
                if name == "snapshot" {
                    first.replace(Some(data));
                }
                name != "snapshot"
            };
            let _ = Browser::read_stream(&url, &abort.signal(), heard).await;
            abort.abort();
            return first.take();
        }
        let es = web_sys::EventSource::new(&url).ok()?;
        let heard = js_sys::Promise::new(&mut |resolve, _| {
            for e in ["snapshot", "error"] {
                let _ = es.add_event_listener_with_callback(e, &resolve);
            }
        });
        let event = JsFuture::from(heard).await;
        es.close();
        event.ok()?.dyn_ref::<web_sys::MessageEvent>()?.data().as_string()
    }

    /// The embed page's event stream: `EventSource` sends no `Authorization` header, so the
    /// stream is read with `fetch` (the token in its header, never in the URL) and parsed by
    /// [`protocol::EventReader`]; its end or an error retries as [`Browser::connect`] does.
    fn stream(b: &Rc<Self>) {
        let Ok(abort) = web_sys::AbortController::new() else {
            Browser::retry(b);
            return;
        };
        let signal = abort.signal();
        b.st.borrow_mut().abort = Some(abort);
        let url = b.url(&Route::Events);
        let w = Rc::downgrade(b);
        spawn_local(async move {
            let heard = |name: &str, data: String| {
                let Some(b) = w.upgrade() else { return false };
                b.st.borrow_mut().failures = 0;
                if name == "snapshot" {
                    b.changed(protocol::inline_snapshot(&data));
                }
                true
            };
            let read = Browser::read_stream(&url, &signal, heard).await;
            if let Some(b) = w.upgrade()
                && !signal.aborted()
            {
                if read.is_some() {
                    b.st.borrow_mut().failures = 0;
                }
                Browser::retry(&b);
            }
        });
    }

    /// Reads the stream at `url` until it ends, or `heard` (the name and the data of each event) says that it was
    /// enough; `Some` when it was opened.
    async fn read_stream(
        url: &str,
        signal: &web_sys::AbortSignal,
        heard: impl Fn(&str, String) -> bool,
    ) -> Option<()> {
        let window = web_sys::window()?;
        let init = web_sys::RequestInit::new();
        init.set_cache(web_sys::RequestCache::NoStore);
        init.set_credentials(web_sys::RequestCredentials::SameOrigin);
        init.set_signal(Some(signal));
        let request = web_sys::Request::new_with_str_and_init(url, &init).ok()?;
        request.headers().set("Accept", "text/event-stream").ok()?;
        with_bearer(&request.headers()).ok()?;
        let resp: web_sys::Response = JsFuture::from(window.fetch_with_request(&request))
            .await
            .ok()?
            .dyn_into()
            .ok()?;
        if resp.status() != 200 {
            return None;
        }
        let reader: web_sys::ReadableStreamDefaultReader = resp.body()?.get_reader().dyn_into().ok()?;
        let mut events = protocol::EventReader::default();
        loop {
            let chunk = JsFuture::from(reader.read()).await.ok()?;
            let done = js_sys::Reflect::get(&chunk, &JsValue::from_str("done"))
                .ok()
                .and_then(|d| d.as_bool())
                .unwrap_or(true);
            if done {
                return Some(());
            }
            let Ok(value) = js_sys::Reflect::get(&chunk, &JsValue::from_str("value")) else {
                return Some(());
            };
            let bytes = js_sys::Uint8Array::new(&value).to_vec();
            for (name, data) in events.push(&bytes) {
                if !heard(&name, data) {
                    return Some(());
                }
            }
        }
    }

    /// Closes the stream and opens it again later (0.5 s doubling to 15 s); the snapshot is
    /// fetched again on reconnection, since events may have been missed.
    fn retry(b: &Rc<Self>) {
        {
            let mut st = b.st.borrow_mut();
            st.let_go();
            // the listeners stay alive until the next connect replaces them (one may be running)
            if st.stopped {
                return;
            }
        }
        let w = Rc::downgrade(b);
        after(b.waits(), move || {
            if let Some(b) = w.upgrade() {
                Browser::connect(&b);
                b.changed(None);
            }
        });
    }

    fn stop(&self) {
        {
            let mut st = self.st.borrow_mut();
            st.stopped = true;
            st.let_go();
            st.listeners.clear();
        }
        // a closed tab's document view goes on the server (its session with it)
        if self.doc {
            self.leave_view();
        }
    }

    /// Closes the view on the server, with the credentials the page still has.
    fn leave_view(&self) {
        let held = HELD.with(|h| h.borrow_mut().release(&self.root, &self.cfg.borrow()));
        if let Some((url, token)) = held {
            close_now(&url, &token);
        }
    }
}

thread_local! {
    /// The sources of the window's documents.
    static OPEN: RefCell<Vec<std::rc::Weak<Browser>>> = const { RefCell::new(Vec::new()) };
    /// The embed page's token (`#token=` of its address, docs/dev/embedding.md), sent as
    /// `Authorization: Bearer` on every request of the page; `None` on other pages.
    static EMBED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The embed page's source, which a renewed token brings back ([`Browser::resume`]).
    static FRAME: RefCell<std::rc::Weak<Browser>> = const { RefCell::new(std::rc::Weak::new()) };
}

/// Runs `f` in `ms` milliseconds.
fn after(ms: u32, f: impl FnOnce() + 'static) {
    if let Some(window) = web_sys::window() {
        let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
            Closure::once_into_js(f).unchecked_ref(),
            i32::try_from(ms).unwrap_or(15_000),
        );
    }
}

/// Waits `ms` milliseconds.
async fn pause(ms: u32) {
    let over = js_sys::Promise::new(&mut |done, _| {
        after(ms, move || {
            let _ = done.call0(&JsValue::NULL);
        });
    });
    let _ = JsFuture::from(over).await;
}

/// Whether this page is an embed page with its token.
fn embedded() -> bool {
    EMBED.with(|e| e.borrow().is_some())
}

thread_local! {
    /// The language said to the server on every request (none: `bicraft-cli view`, whose session has
    /// its own).
    static LANGUAGE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The language of a frame whose embed token gives none.
    static OWN_LANGUAGE: RefCell<String> = const { RefCell::new(String::new()) };
    /// The language the window is to take ([`Runner`]).
    static NEW_LANGUAGE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The next requests are made in the language of `tag`.
fn say_language(tag: &str) {
    LANGUAGE.with(|l| *l.borrow_mut() = protocol::language_tag(tag));
}

/// The language the frame's embed token gives.
fn token_language() -> Option<String> {
    EMBED.with(|e| e.borrow().as_deref().and_then(protocol::embed_language))
}

/// After a renewed embed token: the frame in its language when it is another. Whether it is.
fn renew_language() -> bool {
    let tag = token_language().unwrap_or_else(|| OWN_LANGUAGE.with(|l| l.borrow().clone()));
    let other = LANGUAGE.with(|l| l.borrow().as_deref() != Some(tag.as_str()));
    if other {
        say_language(&tag);
        NEW_LANGUAGE.with(|l| *l.borrow_mut() = Some(tag));
    }
    other
}

/// Adds the embed token and the reader's language, when the page has them, to a request's headers.
fn with_bearer(h: &web_sys::Headers) -> Result<(), JsValue> {
    if let Some(tag) = LANGUAGE.with(|l| l.borrow().clone()) {
        h.set(protocol::LANGUAGE_HEADER, &tag)?;
    }
    EMBED.with(|e| match e.borrow().as_deref() {
        Some(t) => h.set("Authorization", &format!("Bearer {t}")),
        None => Ok(()),
    })
}

/// Takes the renewed embed tokens the embedding page posts (docs/dev/embedding.md, "Renewal in the
/// frame"): from the frame's parent only, checked by [`protocol::renewal`] against the origins
/// the server allows to frame the page; the next requests carry the new token, and the open event
/// stream takes it when it reconnects. The answer goes back to the parent, at an allowed origin
/// only.
fn listen_for_renewals(window: &web_sys::Window) {
    let allowed = protocol::embed_origins(&meta("bicraft-embed-origins").unwrap_or_default());
    let on_message = Closure::<dyn FnMut(web_sys::MessageEvent)>::new(move |e: web_sys::MessageEvent| {
        let Some(parent) = web_sys::window().and_then(|w| w.parent().ok().flatten()) else {
            return;
        };
        if !e.source().is_some_and(|s| js_sys::Object::is(&s, &parent)) {
            return;
        }
        let data = js_sys::JSON::stringify(&e.data())
            .ok()
            .and_then(|s| s.as_string())
            .unwrap_or_default();
        let origin = e.origin();
        let current = EMBED.with(|x| x.borrow().clone());
        let answer = match protocol::renewal(&origin, &data, &allowed, current.as_deref()) {
            Ok(None) => return,
            Ok(Some(token)) => {
                let same = current
                    .as_deref()
                    .is_some_and(|c| protocol::same_reader(c, &token));
                let frame = FRAME.with(|f| f.borrow().upgrade());
                if !same && let Some(b) = &frame {
                    // with the first reader's token still: the new one cannot close their view
                    b.leave_view();
                }
                EMBED.with(|x| *x.borrow_mut() = Some(token));
                let other_words = renew_language();
                match frame {
                    Some(b) if same => {
                        if other_words {
                            b.changed(None);
                        }
                        spawn_local(b.resume());
                    }
                    Some(b) => spawn_local(b.change_reader()),
                    None => {}
                }
                serde_json::json!({"type": protocol::RENEW_RESULT, "accepted": true})
            }
            Err(why) => serde_json::json!({"type": protocol::RENEW_RESULT, "accepted": false, "reason": why}),
        };
        if allowed.iter().any(|a| a.eq_ignore_ascii_case(&origin))
            && let Ok(message) = js_sys::JSON::parse(&answer.to_string())
        {
            let _ = parent.post_message(&message, &origin);
        }
    });
    let _ = window.add_event_listener_with_callback("message", on_message.as_ref().unchecked_ref());
    on_message.forget();
}

thread_local! {
    /// The document views this page's tabs hold, released when the page goes (`pagehide`).
    static HELD: RefCell<protocol::Held> = RefCell::new(protocol::Held::default());
}

/// `POST …/api/close?v=<view>` with the view's token: sent now (a `keepalive` request, so it
/// outlives a page that is going away), its answer awaited in the background and ignored.
fn close_now(url: &str, token: &str) {
    let Some(window) = web_sys::window() else {
        return;
    };
    let init = web_sys::RequestInit::new();
    init.set_cache(web_sys::RequestCache::NoStore);
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    init.set_method("POST");
    // `keepalive` has no setter in web-sys yet
    let _ = js_sys::Reflect::set(init.as_ref(), &JsValue::from_str("keepalive"), &JsValue::TRUE);
    let Ok(request) = web_sys::Request::new_with_str_and_init(url, &init) else {
        return;
    };
    if request.headers().set(TOKEN_HEADER, token).is_err() {
        return;
    }
    if with_bearer(&request.headers()).is_err() {
        return;
    }
    let sent = JsFuture::from(window.fetch_with_request(&request));
    spawn_local(async move {
        let _ = sent.await;
    });
}

/// Most bytes of a PDF fetched for printing.
const MAX_PRINT_BYTES: u64 = 512 << 20;
/// The id of the hidden frame a PDF is printed from (one at a time: the last replaces it).
const PRINT_FRAME: &str = "bicraft-print-frame";

/// Prints workspace PDF `rel`: fetched (`GET /w/<ws>/files/<rel>`), shown as a `blob:` URL of
/// type `application/pdf` in a hidden frame, and printed by the browser's print of that frame
/// once it loads. Anything that fails falls back to the download of the file.
fn print_pdf(ws: &str, rel: &str) {
    let Some(url) = protocol::file_url(ws, rel) else {
        return;
    };
    let (ws, rel) = (ws.to_string(), rel.to_string());
    spawn_local(async move {
        let printed = match fetch_with(&url, "GET", &[], None, MAX_PRINT_BYTES).await {
            Ok((200, bytes)) => print_bytes(&bytes).await,
            _ => false,
        };
        if !printed {
            download(&ws, &rel);
        }
    });
}

/// Prints `bytes` (a PDF) from a hidden frame; false when the browser refuses it (WebKit holds the
/// page's `frame-ancestors` against the page's own PDF) or never ends loading it: the caller then
/// saves the file.
async fn print_bytes(bytes: &[u8]) -> bool {
    let Some((frame, settled)) = print_frame(bytes) else {
        return false;
    };
    let printed = JsFuture::from(settled).await.is_ok_and(|v| v == true);
    if !printed {
        // it must not print later, once the file is saved
        frame.remove();
    }
    printed
}

/// The hidden frame for `bytes`, whose load prints it, and whether it did.
fn print_frame(bytes: &[u8]) -> Option<(web_sys::HtmlIFrameElement, js_sys::Promise)> {
    let doc = web_sys::window()?.document()?;
    if let Some(old) = doc.get_element_by_id(PRINT_FRAME) {
        if let Some(src) = old.get_attribute("src") {
            let _ = web_sys::Url::revoke_object_url(&src);
        }
        old.remove();
    }
    let parts = js_sys::Array::new();
    parts.push(&js_sys::Uint8Array::from(bytes));
    let bag = web_sys::BlobPropertyBag::new();
    bag.set_type("application/pdf");
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &bag).ok()?;
    let src = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
    let frame: web_sys::HtmlIFrameElement = doc.create_element("iframe").ok()?.dyn_into().ok()?;
    frame.set_id(PRINT_FRAME);
    // off screen but laid out (a frame that is not displayed does not print)
    frame
        .set_attribute(
            "style",
            "position:fixed;right:0;bottom:0;width:1px;height:1px;border:0;opacity:0",
        )
        .ok()?;
    // the frame's load and the wait for it: the first of the two settles it
    let target = frame.clone();
    let settled = js_sys::Promise::new(&mut |resolve, _| {
        let waits = resolve.clone();
        let target = target.clone();
        let on_load = Closure::once_into_js(move || {
            let printed = target.content_window().is_some_and(|w| w.print().is_ok());
            let _ = resolve.call1(&JsValue::NULL, &JsValue::from_bool(printed));
        });
        frame.set_onload(Some(on_load.unchecked_ref()));
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&waits, protocol::PRINT_WAIT_MS);
        }
    });
    frame.set_src(&src);
    doc.body()?.append_child(&frame).ok()?;
    Some((frame, settled))
}

/// Saves `bytes` as a download named `name`: a `blob:` URL behind a link with `download`,
/// clicked, then removed; the URL is revoked a minute later (the browser may still be reading it).
fn save_bytes(bytes: &[u8], name: &str) -> Option<()> {
    let window = web_sys::window()?;
    let doc = window.document()?;
    let parts = js_sys::Array::new();
    parts.push(&js_sys::Uint8Array::from(bytes));
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts).ok()?;
    let href = web_sys::Url::create_object_url_with_blob(&blob).ok()?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a").ok()?.dyn_into().ok()?;
    a.set_href(&href);
    a.set_download(name);
    let body = doc.body()?;
    body.append_child(&a).ok()?;
    a.click();
    let _ = body.remove_child(&a);
    let revoke = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&href);
    });
    let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 60_000);
    Some(())
}

/// Asks the server for the glyphs of the characters `ask` names (`GET …/api/font/…`) and hands them
/// to `found`; nothing when it has none.
fn find_faces(ask: Ask, found: bicraft_ui::shell::FacesFound) {
    let pathname = web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .unwrap_or_default();
    let (chars, bold) = (face_server::path(&ask), ask.bold);
    let route = Route::Font(&chars);
    let url = protocol::url(&protocol::api_root(&pathname), &route, &Config::from_meta(meta));
    let limit = protocol::limit(&route);
    spawn_local(async move {
        // a server that cannot answer leaves the characters as boxes
        let answer = match fetch(&url, None, limit).await {
            Ok((200, body)) => face_server::decode_for(&body, bold).unwrap_or_default(),
            _ => Vec::new(),
        };
        found(answer);
    });
}

/// Fetches part `name` of the app (`parts/<name>` beside the page) for `found`: `None` when the
/// server cannot give it.
fn load_part(name: &str, found: bicraft_ui::shell::PartFound) {
    let url = protocol::part_url(name);
    spawn_local(async move {
        // revalidated as the page's own files are: a later load downloads nothing
        let cache = web_sys::RequestCache::NoCache;
        let answer = fetch_cached(&url, None, protocol::MAX_PART_BYTES, cache).await;
        found(match answer {
            Ok((200, body)) => Some(body),
            _ => None,
        });
    });
}

/// Downloads workspace file `rel` (`GET /w/<ws>/files/<rel>`, which answers it as an
/// attachment): a link with `download`, clicked, then removed.
/// Ends the page's sign-in on its server (`POST …/api/logout`, docs/dev/auth.md, "Signing out"),
/// with the page's view and interaction token; once a browser login ended, the page reloads and
/// the server answers as to anyone signed out. The slot gets the number of logins ended (0: the
/// sign-in is a proxy's or an identity provider's, not the server's) or why it failed.
fn sign_out(slot: SignOutSlot) {
    let cfg = Config::from_meta(meta);
    let pathname = web_sys::window()
        .and_then(|w| w.location().pathname().ok())
        .unwrap_or_default();
    let (Some(view), Some(token)) = (cfg.view, cfg.interact_token) else {
        *slot.borrow_mut() = Some(Err("this page has no view of its own".into()));
        return;
    };
    let url = format!("{}api/logout?v={view}", protocol::api_root(&pathname));
    spawn_local(async move {
        let answer = match fetch(&url, Some((&token, "")), 64 * 1024).await {
            Ok((200, body)) => Ok(serde_json::from_slice::<Value>(&body)
                .ok()
                .and_then(|v| v.get("ended").and_then(Value::as_u64))
                .unwrap_or(0)),
            Ok((status, body)) => {
                Err(Failure::Status(status, bicraft_ui::remote::message(&body)).to_string())
            }
            Err(e) => Err(e.to_string()),
        };
        let reload = matches!(answer, Ok(n) if n > 0);
        *slot.borrow_mut() = Some(answer);
        if reload && let Some(w) = web_sys::window() {
            let _ = w.location().reload();
        }
    });
}

fn download(ws: &str, rel: &str) {
    let Some(url) = protocol::file_url(ws, rel) else {
        return;
    };
    let Some(doc) = web_sys::window().and_then(|w| w.document()) else {
        return;
    };
    let Some(a) = doc
        .create_element("a")
        .ok()
        .and_then(|e| e.dyn_into::<web_sys::HtmlAnchorElement>().ok())
    else {
        return;
    };
    a.set_href(&url);
    a.set_download(protocol::file_name(rel));
    if let Some(body) = doc.body() {
        let _ = body.append_child(&a);
        a.click();
        let _ = body.remove_child(&a);
    }
}
