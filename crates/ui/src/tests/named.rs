//! Every control has a role, a name and its state, in every frame the UI tests draw: a plugin of
//! the test windows' egui reads each frame's accessibility tree and fails the test on a control
//! that takes a click or the focus without saying what it is, on one without a name, on a check
//! box or a radio button without its state, and on two controls of a dialog that nothing tells
//! apart. A new dialog, pane or menu is checked by the first test that opens it.
//! Role: validate accessibility (ui)

use std::cell::OnceCell;
use std::collections::HashMap;

use egui::accessibility::is_input;
use egui::accesskit::{Action, Node, NodeId, Role};

#[derive(Default)]
pub(crate) struct Named {
    /// What is wrong in the last frame.
    found: Vec<String>,
}

/// The frame's nodes, by id and by what holds them: listed once something asks, since every frame of
/// every UI test is read and most have nothing to look up.
struct Tree<'a> {
    nodes: &'a [(NodeId, Node)],
    by_id: OnceCell<HashMap<NodeId, &'a Node>>,
    parent: OnceCell<HashMap<NodeId, NodeId>>,
}

impl<'a> Tree<'a> {
    fn new(nodes: &'a [(NodeId, Node)]) -> Self {
        Tree {
            nodes,
            by_id: OnceCell::new(),
            parent: OnceCell::new(),
        }
    }

    fn node(&self, id: NodeId) -> Option<&'a Node> {
        let all = self
            .by_id
            .get_or_init(|| self.nodes.iter().map(|(id, n)| (*id, n)).collect());
        all.get(&id).copied()
    }

    fn parent(&self, id: NodeId) -> Option<NodeId> {
        let all = self.parent.get_or_init(|| {
            self.nodes
                .iter()
                .flat_map(|(id, n)| n.children().iter().map(|c| (*c, *id)))
                .collect()
        });
        all.get(&id).copied()
    }

    /// The name a screen reader reads: the control's own, else its label's.
    fn name(&self, n: &Node) -> String {
        let own = n.label().map(str::to_string);
        own.or_else(|| {
            n.labelled_by()
                .iter()
                .filter_map(|l| self.node(*l))
                .find_map(|l| l.value().or(l.label()).map(str::to_string))
        })
        .unwrap_or_default()
        .trim()
        .to_string()
    }

    fn up(&self, id: NodeId) -> impl Iterator<Item = (NodeId, &'a Node)> + '_ {
        std::iter::successors(self.parent(id), |p| self.parent(*p)).filter_map(|p| Some((p, self.node(p)?)))
    }

    /// The windows open over the root, which is one too.
    fn dialogs(&self) -> impl Iterator<Item = &'a Node> + '_ {
        let windows = self.nodes.iter().filter(|(_, n)| n.role() == Role::Window);
        let held = |id: &NodeId| self.nodes.iter().any(|(_, n)| n.children().contains(id));
        windows.filter(move |(id, _)| held(id)).map(|(_, n)| n)
    }

    /// The controls of `dialog` with a name, each with its role and what tells it apart: the names of
    /// what holds it there, its own, its description and its place in a list.
    fn controls(&self, dialog: &Node) -> Vec<(Role, Vec<String>)> {
        let mut out = Vec::new();
        let mut left: Vec<(NodeId, Vec<String>)> =
            dialog.children().iter().map(|c| (*c, Vec::new())).collect();
        while let Some((id, holds)) = left.pop() {
            let Some(n) = self.node(id).filter(|n| n.role() != Role::Window) else {
                continue;
            };
            let name = self.name(n);
            if is_input(n.role()) && !name.is_empty() {
                let mut key = holds.clone();
                key.push(name.clone());
                key.push(n.description().unwrap_or_default().to_string());
                key.push(n.position_in_set().map(|p| p.to_string()).unwrap_or_default());
                out.push((n.role(), key));
            }
            if !n.children().is_empty() {
                let mut inside = vec![name];
                inside.extend(holds);
                left.extend(n.children().iter().map(|c| (*c, inside.clone())));
            }
        }
        out
    }
}

/// What is wrong with the controls of `nodes`.
fn wrong(nodes: &[(NodeId, Node)]) -> Vec<String> {
    let tree = Tree::new(nodes);
    let mut out = Vec::new();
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
    }
    let mut twice = Vec::new();
    for window in tree.dialogs() {
        let mut seen: HashMap<(Role, Vec<String>), usize> = HashMap::new();
        for control in tree.controls(window) {
            *seen.entry(control).or_default() += 1;
        }
        let name = tree.name(window);
        twice.extend(
            seen.into_iter()
                .filter(|(_, n)| *n > 1)
                .map(|((role, key), n)| format!("{n} times in {name:?}: {role:?} {key:?}")),
        );
    }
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
