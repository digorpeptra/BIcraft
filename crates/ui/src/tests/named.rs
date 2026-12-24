//! Every control has a role, a name and its state, in every frame the UI tests draw: a plugin of
//! the test windows' egui reads each frame's accessibility tree and fails the test on a control
//! that takes a click or the focus without saying what it is, on one without a name, on a check
//! box or a radio button without its state, and on two controls of a dialog that nothing tells
//! apart. A new dialog, pane or menu is checked by the first test that opens it.
//! Role: validate accessibility (ui)

use std::collections::HashMap;

use egui::accessibility::is_input;
use egui::accesskit::{Action, Node, NodeId, Role};

#[derive(Default)]
pub(crate) struct Named {
    /// What is wrong in the last frame.
    found: Vec<String>,
}

/// The frame's nodes, by id and by what holds them.
struct Tree<'a> {
    by_id: HashMap<NodeId, &'a Node>,
    parent: HashMap<NodeId, NodeId>,
}

impl<'a> Tree<'a> {
    fn new(nodes: &'a [(NodeId, Node)]) -> Self {
        Tree {
            by_id: nodes.iter().map(|(id, n)| (*id, n)).collect(),
            parent: nodes
                .iter()
                .flat_map(|(id, n)| n.children().iter().map(|c| (*c, *id)))
                .collect(),
        }
    }

    /// The name a screen reader reads: the control's own, else its label's.
    fn name(&self, n: &Node) -> String {
        let own = n.label().map(str::to_string);
        own.or_else(|| {
            n.labelled_by()
                .iter()
                .filter_map(|l| self.by_id.get(l))
                .find_map(|l| l.value().or(l.label()).map(str::to_string))
        })
        .unwrap_or_default()
        .trim()
        .to_string()
    }

    fn up(&self, id: NodeId) -> impl Iterator<Item = (NodeId, &'a Node)> + '_ {
        std::iter::successors(self.parent.get(&id).copied(), |p| self.parent.get(p).copied())
            .filter_map(|p| Some((p, *self.by_id.get(&p)?)))
    }

    /// The dialog `id` is in, and the names of what holds it there.
    fn context(&self, id: NodeId) -> Option<(NodeId, Vec<String>)> {
        let mut names = Vec::new();
        for (p, n) in self.up(id) {
            // the root is a window too
            if n.role() == Role::Window {
                return self.parent.contains_key(&p).then_some((p, names));
            }
            names.push(self.name(n));
        }
        None
    }
}

/// What is wrong with the controls of `nodes`.
fn wrong(nodes: &[(NodeId, Node)]) -> Vec<String> {
    let tree = Tree::new(nodes);
    let mut out = Vec::new();
    let mut seen: HashMap<(NodeId, Role, Vec<String>), usize> = HashMap::new();
    for (id, n) in nodes {
        let role = n.role();
        let acts = n.supports_action(Action::Click) || n.supports_action(Action::Focus);
        let at = || {
            let inside: Vec<String> = tree
                .up(*id)
                .map(|(_, n)| tree.name(n))
                .filter(|n| !n.is_empty())
                .collect();
            format!("{:?}, inside {inside:?}", n.bounds())
        };
        if acts && matches!(role, Role::Unknown | Role::GenericContainer) {
            out.push(format!("no role: {:?} at {}", tree.name(n), at()));
            continue;
        }
        if !is_input(role) {
            // (a text is its own name; a scroll bar is egui's, and out of the Tab order)
            if n.supports_action(Action::Focus)
                && !matches!(role, Role::Label | Role::ScrollBar)
                && tree.name(n).is_empty()
            {
                out.push(format!("no name: {role:?} at {}", at()));
            }
            continue;
        }
        let name = tree.name(n);
        if name.is_empty() {
            out.push(format!("no name: {role:?} at {}", at()));
            continue;
        }
        if matches!(role, Role::CheckBox | Role::RadioButton | Role::Switch) && n.toggled().is_none() {
            out.push(format!("no state: {role:?} {name:?} at {}", at()));
        }
        if let Some((window, mut key)) = tree.context(*id) {
            key.push(name);
            key.push(n.description().unwrap_or_default().to_string());
            key.push(n.position_in_set().map(|p| p.to_string()).unwrap_or_default());
            *seen.entry((window, role, key)).or_default() += 1;
        }
    }
    let mut twice: Vec<String> = seen
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|((window, role, key), n)| {
            let window = tree.by_id.get(&window).map(|w| tree.name(w));
            format!("{n} times in {window:?}: {role:?} {key:?}")
        })
        .collect();
    twice.sort();
    out.extend(twice);
    out
}

impl egui::Plugin for Named {
    fn debug_name(&self) -> &'static str {
        "every control has a role, a name and its state"
    }

    /// Fails for the frame before, as `greyed` does and for its reason.
    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        if ui.ctx().current_pass_index() == 0 && !self.found.is_empty() {
            let found = std::mem::take(&mut self.found);
            panic!("controls a screen reader cannot tell: {found:#?}");
        }
    }

    fn output_hook(&mut self, _: &egui::Context, out: &mut egui::FullOutput) {
        if let Some(tree) = &out.platform_output.accesskit_update {
            self.found = wrong(&tree.nodes);
        }
    }
}

/// The check itself, on controls that lack a role, a name or their state, and on two of one name.
#[test]
fn a_control_a_screen_reader_cannot_tell_is_found() {
    use egui::{Sense, WidgetInfo, vec2};
    let frame = |add: &dyn Fn(&mut egui::Ui)| {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        // a window sizes itself in its first frame
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                egui::Window::new("Dialog")
                    .collapsible(false)
                    .anchor(egui::Align2::CENTER_CENTER, vec2(0.0, 0.0))
                    .show(ui.ctx(), |ui| add(ui));
            });
            out.textures_delta.clear();
            if let Some(tree) = out.platform_output.accesskit_update
                && ctx.cumulative_pass_nr() > 1
            {
                return wrong(&tree.nodes).join("; ");
            }
        }
        panic!("no accessibility tree")
    };
    let painted = |ui: &mut egui::Ui| ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click()).1;
    let said = |x: &str, what: &str| assert!(x.contains(what), "{what:?} not in {x:?}");
    said(&frame(&|ui| drop(painted(ui))), "no role");
    said(
        &frame(&|ui| drop(ui.text_edit_singleline(&mut String::new()))),
        "no name: TextInput",
    );
    said(
        &frame(&|ui| painted(ui).widget_info(|| WidgetInfo::labeled(Role::RadioButton, true, "On"))),
        "no state: RadioButton",
    );
    let twice = |ui: &mut egui::Ui| drop((ui.button("Remove"), ui.button("Remove")));
    said(&frame(&twice), "2 times in");
    // told apart by the parts they are in
    let parts = |ui: &mut egui::Ui| {
        for name in ["Background", "Wallpaper"] {
            crate::widgets::part(ui, name, |ui| drop(ui.button("Remove")));
        }
    };
    assert_eq!(frame(&parts), "");
}
