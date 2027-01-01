//! The full app's window in words, for a screen reader's own keys in the browser (docs/dev/interface.md,
//! "Screen readers in the browser"): eframe drops the accessibility tree egui builds there, so the browser shell
//! keeps a visually hidden copy of it beside the canvas, made here. A heading for each section
//! of the window in the order Ctrl+F6 visits them (`crate::keyboard`), and under it what the
//! section shows: texts, lists, tables, and controls that do what a click on the drawn ones does.
//! An open dialog stands alone, an open menu comes first. The copy is made while the keyboard
//! moves the focus, or once the reader asked for it with the one button it otherwise holds; a
//! window used with the pointer builds no tree. The reading views have the report in words
//! instead (`crate::outline`).
//! Role: describe accessibility (ui)

use std::collections::{HashMap, HashSet};

use egui::accesskit::{Action, ActionRequest, Node, NodeId, Role, Toggled, TreeId, TreeUpdate};
use egui::{Context, Event, FullOutput};

use crate::App;
use crate::i18n::Lang;
use crate::spoken::{Speaker, Tree, role_word, value_words};

/// Most elements of the copy, and most characters of one text.
const MAX_ELEMENTS: usize = 4_000;
const MAX_TEXT: usize = 1_000;
/// Deepest part of the tree read.
const MAX_DEPTH: usize = 64;

/// The id of the button that asks for the copy.
pub const ASK: &str = "ask";

/// An element of the copy: its text, or its children.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Element {
    pub tag: &'static str,
    /// Names a control from one copy to the next, so that its element stays; empty for the rest.
    pub id: String,
    pub attributes: Vec<(&'static str, String)>,
    pub text: String,
    pub children: Vec<Element>,
}

impl Element {
    fn text(tag: &'static str, text: &str) -> Element {
        Element {
            tag,
            text: text.chars().take(MAX_TEXT).collect(),
            ..Element::default()
        }
    }

    fn holding(tag: &'static str, children: Vec<Element>) -> Element {
        Element {
            tag,
            children,
            ..Element::default()
        }
    }

    fn with(mut self, name: &'static str, value: impl Into<String>) -> Element {
        self.attributes.push((name, value.into()));
        self
    }
}

/// What using a control of the copy did, for the shell that keeps the page's own focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Used {
    /// It was clicked: the reader stays where it reads.
    Clicked,
    /// The window's focus went to it (a text box to type in): the page's goes to the canvas.
    Entered,
}

/// Makes the copy from each frame's accessibility tree (an egui plugin).
#[derive(Default)]
pub struct WindowWords {
    /// The reader asked for the copy.
    asked: bool,
    /// The full app is shown and its tree is built.
    on: bool,
    lang: Option<Lang>,
    title: String,
    /// The window's parts, in order, and the part each widget is in.
    parts: Vec<String>,
    place: HashMap<NodeId, usize>,
    /// What a control of the copy does.
    acts: HashMap<String, (NodeId, Action)>,
    copy: Vec<Element>,
    fresh: bool,
}

/// Whether the accessibility tree is wanted: the keyboard moves the focus, or the copy was asked
/// for.
pub fn wanted(app: &App, ctx: &Context) -> bool {
    app.keyboard.keyboard || ctx.with_plugin::<WindowWords, _>(|w| w.asked).unwrap_or(false)
}

/// The copy when it changed, `app` having drawn its frame.
pub fn changed(app: &App, ctx: &Context) -> Option<Vec<Element>> {
    let full = !app.chrome.reading() && !app.ended;
    let on = full && wanted(app, ctx);
    let (parts, place) = if on {
        crate::keyboard::places(app, ctx)
    } else {
        Default::default()
    };
    ctx.with_plugin::<WindowWords, _>(|w| {
        let l = app.lang;
        w.on = on;
        w.lang = Some(l);
        w.title = app.window_title();
        w.parts = parts;
        w.place = place;
        if !on {
            let button = Element {
                id: ASK.into(),
                ..Element::text(
                    "button",
                    l.t(
                        "Show the window's panes and controls to the screen reader",
                        "Montrer les volets et les commandes de la fenêtre au lecteur d'écran",
                    ),
                )
            };
            w.acts.clear();
            w.put(if full { vec![control(button)] } else { Vec::new() });
        }
        std::mem::take(&mut w.fresh).then(|| w.copy.clone())
    })?
}

/// The reader used the control `id` of the copy: what it does goes in the window's next events.
pub fn operate(app: &mut App, ctx: &Context, events: &mut Vec<Event>, id: &str) -> Option<Used> {
    let act = ctx.with_plugin::<WindowWords, _>(|w| {
        if id == ASK {
            w.asked = true;
        }
        w.acts.get(id).copied()
    })?;
    ctx.request_repaint();
    let (target_node, action) = act?;
    // a dialog it opens takes the focus, as one opened from the keyboard
    app.keyboard.keyboard = true;
    // the element says its own new state
    ctx.with_plugin::<Speaker, _>(|s| s.used(target_node));
    events.push(Event::AccessKitActionRequest(ActionRequest {
        action,
        target_tree: TreeId::ROOT,
        target_node,
        data: None,
    }));
    Some(if action == Action::Click {
        Used::Clicked
    } else {
        Used::Entered
    })
}

/// A button out of the Tab order, which goes through the canvas.
fn control(e: Element) -> Element {
    e.with("type", "button").with("tabindex", "-1")
}

/// A frame's tree as it is read into elements.
struct Reader<'a> {
    l: Lang,
    tree: Tree<'a>,
    place: &'a HashMap<NodeId, usize>,
    /// The texts that name a control: read with it.
    names: HashSet<NodeId>,
    out: Vec<Vec<Element>>,
    acts: HashMap<String, (NodeId, Action)>,
    left: usize,
}

impl Reader<'_> {
    /// Reads `id` and what it holds, in part `part` unless it is known to be in another.
    fn read(&mut self, id: NodeId, part: Option<usize>, depth: usize) {
        let Some(&n) = self.tree.by_id.get(&id) else {
            return;
        };
        if depth == 0 || self.left == 0 {
            return;
        }
        let part = self.place.get(&id).copied().or(part);
        let mut whole = false;
        if let Some(out) = part.filter(|p| *p < self.out.len()) {
            let item = matches!(n.role(), Role::TreeItem | Role::ListItem | Role::ListBoxOption);
            let made = match n.role() {
                Role::Table => {
                    whole = true;
                    self.table(n)
                }
                Role::Figure => self.figure(id, n),
                _ => self.one(id, n).into_iter().collect(),
            };
            self.left = self.left.saturating_sub(made.len());
            if let Some(list) = self.out.get_mut(out) {
                for e in made {
                    if !item {
                        list.push(e);
                        continue;
                    }
                    let e = Element::holding("li", vec![e]);
                    match list.last_mut().filter(|l| l.tag == "ul") {
                        Some(ul) => ul.children.push(e),
                        None => list.push(Element::holding("ul", vec![e])),
                    }
                }
            }
        }
        if !whole {
            for c in n.children() {
                self.read(*c, part, depth - 1);
            }
        }
    }

    /// A text or a control.
    fn one(&mut self, id: NodeId, n: &Node) -> Option<Element> {
        let name = self.tree.name(n);
        let click = n.supports_action(Action::Click);
        let word = role_word(self.l, n.role());
        if word.is_none() && !click {
            let text = n.value().or(n.label()).unwrap_or_default().trim();
            let read = matches!(
                n.role(),
                Role::Label | Role::Status | Role::Image | Role::Heading | Role::ProgressIndicator
            );
            return (read && !text.is_empty() && !self.names.contains(&id)).then(|| Element::text("p", text));
        }
        if name.is_empty() || matches!(n.role(), Role::Window | Role::ScrollBar | Role::Splitter) {
            return None;
        }
        // what is typed or dragged is reached, the rest is clicked; a kind HTML has no button for
        // is said in words, with its value
        let entered = matches!(
            n.role(),
            Role::TextInput | Role::MultilineTextInput | Role::Slider | Role::SpinButton
        );
        let mut text = name.clone();
        if entered || n.role() == Role::ComboBox {
            for more in [word.map(str::to_string), value_words(n)].into_iter().flatten() {
                text.push_str(", ");
                text.push_str(&more);
            }
        }
        let action = if entered || !click {
            Action::Focus
        } else {
            Action::Click
        };
        let mut e = self.button(id, n, &text, action);
        let on = |t: Toggled| match t {
            Toggled::True => "true",
            Toggled::False => "false",
            Toggled::Mixed => "mixed",
        };
        match (n.role(), n.toggled()) {
            (Role::CheckBox | Role::Switch, t) => {
                e = e
                    .with("role", "checkbox")
                    .with("aria-checked", on(t.unwrap_or(Toggled::False)));
            }
            (Role::RadioButton, t) => {
                let checked = t == Some(Toggled::True);
                e = e
                    .with("role", "radio")
                    .with("aria-checked", if checked { "true" } else { "false" });
            }
            (Role::Tab, t) => {
                if t == Some(Toggled::True) || n.is_selected() == Some(true) {
                    e = e.with("aria-current", "true");
                }
            }
            (Role::Link, _) => e = e.with("role", "link"),
            // egui gives a state to every button: "not pressed" would be said of each of them
            (_, Some(t @ (Toggled::True | Toggled::Mixed))) => e = e.with("aria-pressed", on(t)),
            _ => {}
        }
        if let Some(open) = n.is_expanded() {
            e = e.with("aria-expanded", if open { "true" } else { "false" });
        }
        Some(e)
    }

    fn button(&mut self, id: NodeId, n: &Node, text: &str, action: Action) -> Element {
        let key = id.0.to_string();
        let mut e = control(Element::text("button", text));
        if n.is_disabled() {
            e = e.with("aria-disabled", "true");
        } else {
            self.acts.insert(key.clone(), (id, action));
        }
        if let Some(d) = n
            .description()
            .filter(|d| !d.trim().is_empty() && !text.contains(*d))
        {
            e = e.with("aria-description", d);
        }
        e.id = key;
        e
    }

    /// A visual: a heading that selects it, and its alt text.
    fn figure(&mut self, id: NodeId, n: &Node) -> Vec<Element> {
        let name = self.tree.name(n);
        if name.is_empty() {
            return Vec::new();
        }
        let mut b = self.button(id, n, &name, Action::Focus);
        b.attributes.retain(|(k, _)| *k != "aria-description");
        let selected = n.is_selected() == Some(true);
        let b = b.with("aria-pressed", if selected { "true" } else { "false" });
        let alt = n.description().filter(|d| !d.trim().is_empty());
        std::iter::once(Element::holding("h3", vec![b]))
            .chain(alt.map(|d| Element::text("p", d)))
            .collect()
    }

    /// The values of a visual (`crate::visual_table`).
    fn table(&self, n: &Node) -> Vec<Element> {
        let held = |n: &Node| -> Vec<&Node> {
            n.children()
                .iter()
                .filter_map(|c| self.tree.by_id.get(c).copied())
                .collect()
        };
        let caption = Element::text("caption", &self.tree.name(n));
        let rows = held(n).into_iter().map(|row| {
            let cells = held(row).into_iter().map(|c| {
                let text = c.label().or(c.value()).unwrap_or_default();
                if c.role() == Role::ColumnHeader {
                    Element::text("th", text).with("scope", "col")
                } else {
                    Element::text("td", text)
                }
            });
            Element::holding("tr", cells.collect())
        });
        let body = Element::holding("tbody", rows.take(self.left).collect());
        vec![Element::holding("table", vec![caption, body])]
    }
}

impl WindowWords {
    fn put(&mut self, copy: Vec<Element>) {
        if self.copy != copy {
            self.copy = copy;
            self.fresh = true;
        }
    }

    fn read(&mut self, l: Lang, tree: &TreeUpdate) {
        let Some(root) = tree.tree.as_ref().map(|t| t.root) else {
            return;
        };
        let names = tree
            .nodes
            .iter()
            .flat_map(|(_, n)| n.labelled_by().iter().copied())
            .collect();
        let mut r = Reader {
            l,
            tree: Tree::new(tree),
            place: &self.place,
            names,
            out: vec![Vec::new(); self.parts.len()],
            acts: HashMap::new(),
            left: MAX_ELEMENTS,
        };
        r.read(root, None, MAX_DEPTH);
        // a dialog's part has the name of its window
        let mut names = self.parts.clone();
        for (i, name) in names.iter_mut().enumerate().filter(|(_, n)| n.is_empty()) {
            let inside = self.place.iter().filter(|(_, p)| **p == i);
            let title = inside
                .filter_map(|(id, _)| r.tree.dialog(*id))
                .map(|(_, title)| title)
                .find(|t| !t.is_empty());
            *name = title.unwrap_or_else(|| l.t("Dialog", "Boîte de dialogue").to_string());
        }
        let (parts, acts, full) = (r.out, r.acts, r.left == 0);
        let mut copy = vec![Element::text("h1", &self.title)];
        for (name, held) in names.iter().zip(parts) {
            if !held.is_empty() {
                copy.push(Element::text("h2", name));
                copy.extend(held);
            }
        }
        if full {
            copy.push(Element::text(
                "p",
                l.t(
                    "The window shows more than is listed here.",
                    "La fenêtre en montre plus que cette liste.",
                ),
            ));
        }
        self.acts = acts;
        self.put(copy);
    }
}

impl egui::Plugin for WindowWords {
    fn debug_name(&self) -> &'static str {
        "the window in words for a screen reader in the browser"
    }

    fn output_hook(&mut self, ctx: &Context, out: &mut FullOutput) {
        if let Some(tree) = &out.platform_output.accesskit_update
            && self.on
            && let Some(l) = self.lang
        {
            self.read(l, tree);
            // the shell takes it in the next frame
            if self.fresh {
                ctx.request_repaint();
            }
        }
    }
}
