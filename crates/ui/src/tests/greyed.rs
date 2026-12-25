//! A greyed control says why, in every frame the UI tests draw: a plugin of the test windows'
//! egui reads each frame's accessibility tree and fails the test on a disabled control without a
//! description, or whose description only repeats its name. A control in a greyed part of a dialog
//! may leave it to that part.
//! Role: validate button (ui)

use std::collections::HashMap;

use egui::accesskit::{Node, NodeId, Role};

#[derive(Default)]
pub(crate) struct Greyed {
    /// The last frame's greyed controls that do not say why.
    found: Vec<String>,
}

/// Not controls: nothing to say why about.
fn passive(role: Role) -> bool {
    matches!(
        role,
        Role::GenericContainer
            | Role::Group
            | Role::Image
            | Role::Label
            | Role::Pane
            | Role::ScrollView
            | Role::TextRun
            | Role::Unknown
            | Role::Window
    )
}

/// The disabled controls of `nodes` that do not say why: role and name.
fn silent(nodes: &[(NodeId, Node)]) -> Vec<String> {
    // (most frames have none, and every frame of every UI test is read)
    let mute = |n: &Node| {
        n.is_disabled()
            && !passive(n.role())
            && !n
                .description()
                .is_some_and(|d| !d.is_empty() && Some(d) != n.label())
    };
    if !nodes.iter().any(|(_, n)| mute(n)) {
        return Vec::new();
    }
    let by_id: HashMap<NodeId, &Node> = nodes.iter().map(|(id, n)| (*id, n)).collect();
    let mut parent = HashMap::new();
    for (id, n) in nodes {
        for c in n.children() {
            parent.insert(*c, *id);
        }
    }
    let name = |n: &Node| {
        n.label().map(str::to_string).or_else(|| {
            n.labelled_by()
                .iter()
                .filter_map(|l| by_id.get(l))
                .find_map(|l| l.value().or(l.label()).map(str::to_string))
        })
    };
    // by the part it is in
    let explained = |id: NodeId| {
        let mut at = id;
        while let Some(p) = parent.get(&at) {
            at = *p;
            if by_id
                .get(p)
                .is_some_and(|n| n.is_disabled() && n.description().is_some_and(|d| !d.is_empty()))
            {
                return true;
            }
        }
        false
    };
    nodes
        .iter()
        .filter(|(id, n)| mute(n) && !explained(*id))
        .map(|(_, n)| format!("{:?} {:?}", n.role(), name(n).unwrap_or_default()))
        .collect()
}

impl egui::Plugin for Greyed {
    fn debug_name(&self) -> &'static str {
        "greyed controls say why"
    }

    /// Fails for the frame before: egui panics when the textures of a frame are dropped unread,
    /// and a panic in a panic would end the whole run, so not from [`Self::output_hook`].
    fn on_begin_pass(&mut self, ui: &mut egui::Ui) {
        if ui.ctx().current_pass_index() == 0 && !self.found.is_empty() {
            let found = std::mem::take(&mut self.found);
            panic!("greyed without a reason: {found:#?}");
        }
    }

    fn output_hook(&mut self, _: &egui::Context, out: &mut egui::FullOutput) {
        if let Some(tree) = &out.platform_output.accesskit_update {
            self.found = silent(&tree.nodes);
        }
    }
}

/// The check itself: a greyed button is found silent, then passes with a reason, its own or its
/// part's.
#[test]
fn a_greyed_control_without_a_reason_is_found() {
    use crate::widgets::Why;
    let frame = |add: &dyn Fn(&mut egui::Ui)| {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| add(ui));
        out.textures_delta.clear();
        let tree = out.platform_output.accesskit_update;
        silent(&tree.expect("the accessibility tree").nodes)
    };
    let button = |ui: &mut egui::Ui| ui.add_enabled(false, egui::Button::new("Go"));
    assert_eq!(
        frame(&|ui| {
            button(ui);
        }),
        [r#"Button "Go""#]
    );
    assert!(
        frame(&|ui| {
            button(ui).why(false, "Pick one first.");
        })
        .is_empty()
    );
    assert!(
        frame(&|ui| {
            ui.add_enabled_ui(false, |ui| ui.button("Go"))
                .response
                .why(false, "Pick one first.");
        })
        .is_empty()
    );
}
