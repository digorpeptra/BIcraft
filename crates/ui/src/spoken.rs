//! What a screen reader is told in the browser, where eframe drops the accessibility tree egui
//! builds (docs/dev/interface.md, "Screen readers in the browser"): the control the keyboard moved to (its name,
//! what it
//! is, its state and value, its place, the dialog it is in when that is a new one), the state a
//! key changed there, and the live regions whose text changed. [`Speaker`] reads it from each
//! frame's accessibility tree, so every pane, dialog and grid is told as the desktop app gives it
//! to the system; the browser shell writes it in a live region of the page. Each is said once,
//! when it changes. The tree is built only while the keyboard moves the focus ([`listen`]): a
//! window used with the pointer pays nothing for it.
//! Role: describe accessibility (ui)

use std::collections::HashMap;

use egui::accesskit::{Node, NodeId, Role, Toggled, TreeUpdate};
use egui::{Context, FullOutput};

use crate::App;
use crate::i18n::Lang;

/// Most characters of one text said.
const MAX_SAID: usize = 1_000;

/// The control that has the focus, as it was last said.
#[derive(Debug, Clone, PartialEq)]
struct At {
    id: NodeId,
    name: String,
    state: String,
}

/// Follows the accessibility tree from one frame to the next (an egui plugin).
#[derive(Default)]
pub struct Speaker {
    at: Option<At>,
    /// The dialog the focus is in.
    dialog: Option<NodeId>,
    /// The text of each live region; `None` before the first tree, whose texts are not news.
    live: Option<HashMap<NodeId, String>>,
    /// What is still to say.
    said: Vec<String>,
    /// The last frame added to it.
    fresh: bool,
    /// The control used in the page's words (`crate::window_words`), whose element says its new
    /// state itself.
    used: Option<NodeId>,
}

/// What is to be said, `app` having drawn its frame, in one go: what one key changes comes over two
/// or three frames (the control, then the section it is in), and a page's live region keeps only
/// the last text written in it. So nothing is given until a frame adds nothing.
pub fn heard(app: &App, ctx: &Context) -> Option<String> {
    let listening = crate::window_words::wanted(app, ctx);
    let said = ctx.with_plugin::<Speaker, _>(|s| {
        if !listening {
            *s = Speaker::default();
        }
        if std::mem::take(&mut s.fresh) {
            ctx.request_repaint();
            return Vec::new();
        }
        std::mem::take(&mut s.said)
    })?;
    (!said.is_empty()).then(|| said.join(". ").chars().take(MAX_SAID).collect())
}

/// [`heard`], for a window whose accessibility tree nothing else reads: turns the accessibility
/// tree on while the keyboard moves the focus or the window is read in words, and off once the
/// pointer is used.
pub fn listen(app: &App, ctx: &Context) -> Option<String> {
    if crate::window_words::wanted(app, ctx) {
        ctx.enable_accesskit();
    } else {
        ctx.disable_accesskit();
    }
    heard(app, ctx)
}

/// What the control is, in `l`; nothing for what needs no word (a text, a group).
pub(crate) fn role_word(l: Lang, role: Role) -> Option<&'static str> {
    Some(match role {
        Role::Button => l.t("button", "bouton"),
        Role::CheckBox | Role::Switch => l.t("check box", "case à cocher"),
        Role::RadioButton => l.t("radio button", "bouton radio"),
        Role::TextInput | Role::MultilineTextInput => l.t("text box", "zone de texte"),
        Role::ComboBox => l.t("list", "liste"),
        Role::Slider => l.t("slider", "curseur"),
        Role::SpinButton => l.t("number box", "zone numérique"),
        Role::Link => l.t("link", "lien"),
        Role::Tab => l.t("tab", "onglet"),
        Role::MenuItem => l.t("menu item", "élément de menu"),
        Role::TreeItem => l.t("tree item", "élément d'arborescence"),
        Role::Figure => l.t("visual", "visuel"),
        _ => return None,
    })
}

/// A frame's accessibility tree, by control.
pub(crate) struct Tree<'a> {
    pub by_id: HashMap<NodeId, &'a Node>,
    parent: HashMap<NodeId, NodeId>,
}

impl<'a> Tree<'a> {
    pub fn new(tree: &'a TreeUpdate) -> Tree<'a> {
        Tree {
            by_id: tree.nodes.iter().map(|(id, n)| (*id, n)).collect(),
            parent: tree
                .nodes
                .iter()
                .flat_map(|(id, n)| n.children().iter().map(|c| (*c, *id)))
                .collect(),
        }
    }

    pub fn name(&self, n: &Node) -> String {
        let own = n.label().map(str::to_string);
        let name = own.or_else(|| {
            n.labelled_by()
                .iter()
                .filter_map(|l| self.by_id.get(l))
                .find_map(|l| l.value().or(l.label()).map(str::to_string))
        });
        // a text field without a name of its own: its hint
        name.or_else(|| n.placeholder().map(str::to_string))
            .unwrap_or_default()
            .trim()
            .to_string()
    }

    /// How many items the set that holds `id` has.
    fn size_of_set(&self, id: NodeId) -> Option<usize> {
        std::iter::successors(self.parent.get(&id), |p| self.parent.get(p))
            .take(self.by_id.len())
            .find_map(|p| self.by_id.get(p)?.size_of_set())
    }

    /// The window that holds `id`, the app's own left out.
    pub fn dialog(&self, id: NodeId) -> Option<(NodeId, String)> {
        // a malformed tree has no more levels than nodes
        std::iter::successors(self.parent.get(&id), |p| self.parent.get(p))
            .take(self.by_id.len())
            .find_map(|p| {
                let n = self.by_id.get(p)?;
                (n.role() == Role::Window && self.parent.contains_key(p)).then(|| (*p, self.name(n)))
            })
    }
}

/// The value of a control: a text, or a number to the hundredth.
pub(crate) fn value_words(n: &Node) -> Option<String> {
    let text = n.value().filter(|v| !v.trim().is_empty()).map(str::to_string);
    text.or_else(|| {
        n.numeric_value()
            .map(|v| ((v * 100.0).round() / 100.0).to_string())
    })
}

/// The state and the value of a control, in words.
fn state(l: Lang, n: &Node) -> String {
    let mut out: Vec<String> = Vec::new();
    let boxed = matches!(n.role(), Role::CheckBox | Role::Switch);
    match n.toggled() {
        Some(Toggled::True) if boxed => out.push(l.t("checked", "cochée").into()),
        Some(Toggled::False) if boxed => out.push(l.t("not checked", "non cochée").into()),
        Some(Toggled::Mixed) if boxed => out.push(l.t("partly checked", "partiellement cochée").into()),
        Some(Toggled::True) => out.push(l.t("selected", "sélectionné").into()),
        _ if n.role() == Role::Tab && n.is_selected() == Some(true) => {
            out.push(l.t("selected", "sélectionné").into());
        }
        _ => {}
    }
    match n.is_expanded() {
        Some(true) => out.push(l.t("expanded", "développé").into()),
        Some(false) => out.push(l.t("collapsed", "réduit").into()),
        None => {}
    }
    // what is typed is echoed by the screen reader itself
    let typed = matches!(n.role(), Role::TextInput | Role::MultilineTextInput);
    if !typed {
        out.extend(value_words(n));
    }
    if n.is_disabled() {
        out.push(l.t("unavailable", "indisponible").into());
    }
    if n.is_read_only() {
        out.push(l.t("read-only", "lecture seule").into());
    }
    out.join(", ")
}

impl Speaker {
    /// The control `id` was used in the page's words.
    pub(crate) fn used(&mut self, id: NodeId) {
        self.used = Some(id);
    }

    /// Takes in a frame's tree.
    fn read(&mut self, l: Lang, tree: &TreeUpdate) {
        let before = self.said.len();
        let t = Tree::new(tree);
        self.focus(l, &t, tree.focus);
        let live: HashMap<NodeId, String> = tree
            .nodes
            .iter()
            .filter(|(_, n)| n.live().is_some_and(|x| x != egui::accesskit::Live::Off))
            .map(|(id, n)| (*id, n.label().or(n.value()).unwrap_or_default().to_string()))
            .collect();
        if let Some(before) = &self.live {
            for (id, _) in &tree.nodes {
                if let Some(text) = live.get(id).filter(|x| !x.trim().is_empty())
                    && before.get(id) != Some(text)
                {
                    self.said.push(text.clone());
                }
            }
        }
        self.live = Some(live);
        self.fresh = self.said.len() > before;
    }

    fn focus(&mut self, l: Lang, t: &Tree<'_>, id: NodeId) {
        let Some(n) = t.by_id.get(&id).filter(|_| t.parent.contains_key(&id)) else {
            // nothing has the focus
            self.at = None;
            return;
        };
        let now = At {
            id,
            name: t.name(n),
            state: state(l, n),
        };
        let Some(before) = self.at.replace(now.clone()) else {
            self.arrive(l, t, n, &now);
            return;
        };
        if before.id != now.id || before.name != now.name {
            self.used = None;
            self.arrive(l, t, n, &now);
        } else if before.state != now.state && !now.state.is_empty() && self.used != Some(id) {
            self.said.push(now.state);
        }
    }

    /// The focus came to `n`.
    fn arrive(&mut self, l: Lang, t: &Tree<'_>, n: &Node, now: &At) {
        let dialog = t.dialog(now.id);
        let mut words: Vec<String> = Vec::new();
        if let Some((id, name)) = &dialog
            && self.dialog != Some(*id)
            && !name.is_empty()
        {
            words.push(crate::tr!(l, "{name}, dialog", "{name}, boîte de dialogue", name));
        }
        self.dialog = dialog.map(|(id, _)| id);
        words.push(now.name.clone());
        words.extend(role_word(l, n.role()).map(str::to_string));
        words.push(now.state.clone());
        if let (Some(at), Some(of)) = (n.position_in_set(), t.size_of_set(now.id)) {
            let at = at.saturating_add(1);
            words.push(crate::tr!(l, "{at} of {n}", "{at} sur {n}", at, n = of));
        }
        // a tooltip that only repeats the name, or a state, is not read again
        let more = n
            .description()
            .filter(|d| !now.name.contains(*d) && !now.state.contains(*d));
        words.extend(more.map(str::to_string));
        words.retain(|w| !w.trim().is_empty());
        if !words.is_empty() {
            self.said.push(words.join(", "));
        }
    }
}

impl egui::Plugin for Speaker {
    fn debug_name(&self) -> &'static str {
        "what a screen reader is told in the browser"
    }

    fn output_hook(&mut self, ctx: &Context, out: &mut FullOutput) {
        if let Some(tree) = &out.platform_output.accesskit_update {
            self.read(crate::egui_names::lang(ctx), tree);
            // the shell takes it in the next frame
            if !self.said.is_empty() {
                ctx.request_repaint();
            }
        }
    }
}
