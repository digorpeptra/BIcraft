//! The signature help and the hover of a function in the DAX editors (the formula bar, the DAX
//! query view, the TMDL view): the engine's functions, the model's user-defined functions with
//! their doc comment, and the ones the text itself defines (`DEFINE FUNCTION`), which win.
//! Role: describe dax-expression (ui)

use std::sync::Arc;

use egui::text::{CCursor, LayoutJob, TextFormat};
use egui::{Galley, Id, RichText, Stroke, vec2};
use serde_json::Value;

use crate::dax_text::{self, Func};
use crate::i18n::Lang;
use crate::theme::Tokens;

/// Longest description shown in a tooltip, in characters.
const MAX_DESCRIPTION: usize = 1200;

/// The model's user-defined functions, from the snapshot.
pub(crate) fn user_functions(snap: Option<&Value>) -> Vec<Func> {
    let s = |f: &Value, k: &str| f.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    snap.and_then(|s| s.pointer("/model/functions"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|f| dax_text::user_function(&s(f, "name"), &s(f, "expression"), &s(f, "description")))
        .collect()
}

/// Where a function's name is looked up: the text's own definitions, then the model's, then the
/// engine's list.
pub(crate) struct Lookup<'a> {
    pub text: &'a str,
    pub snap: Option<&'a Value>,
    pub known: &'a [Func],
}

impl Lookup<'_> {
    pub(crate) fn find(&self, name: &str) -> Option<Func> {
        let named = |f: &Func| f.name.eq_ignore_ascii_case(name);
        if let Some(f) = self.known.iter().find(|f| named(f)) {
            return Some(f.clone());
        }
        dax_text::defined_functions(self.text)
            .into_iter()
            .find(named)
            .or_else(|| user_functions(self.snap).into_iter().find(named))
    }
}

/// The signature of the call at byte `cursor` of the text, the argument being typed underlined,
/// under `pos`; with what the doc comment says of that parameter.
pub(crate) fn signature_ui(
    ctx: &egui::Context,
    id: Id,
    look: &Lookup<'_>,
    cursor: usize,
    pos: egui::Pos2,
    t: &Tokens,
    l: Lang,
) {
    let Some((name, arg)) = dax_text::call_at(look.text, cursor) else {
        return;
    };
    let Some(f) = look.find(&name) else {
        return;
    };
    let active = dax_text::param_index(&f, arg);
    let mut job = LayoutJob::default();
    let font = crate::formula::mono();
    let plain = TextFormat {
        font_id: font.clone(),
        color: t.text,
        ..Default::default()
    };
    let on = TextFormat {
        font_id: font,
        color: t.contextual,
        underline: Stroke::new(1.0, t.contextual),
        ..Default::default()
    };
    job.append(&f.name, 0.0, plain.clone());
    job.append("(", 0.0, plain.clone());
    for (i, (p, optional, repeating)) in f.params.iter().enumerate() {
        let sep = if i == 0 { "" } else { ", " };
        let fmt = if Some(i) == active {
            on.clone()
        } else {
            plain.clone()
        };
        if *optional {
            job.append("[", 0.0, plain.clone());
            job.append(sep, 0.0, plain.clone());
            job.append(p, 0.0, fmt);
            job.append("]", 0.0, plain.clone());
        } else {
            job.append(sep, 0.0, plain.clone());
            job.append(p, 0.0, fmt);
        }
        if *repeating && !f.params.get(i + 1).is_some_and(|q| q.2) {
            job.append(", …", 0.0, plain.clone());
        }
    }
    job.append(")", 0.0, plain);
    let (en, fr) = &f.description;
    let doc = active.and_then(|i| f.params.get(i)).and_then(|(p, _, _)| {
        let d = dax_text::param_doc(l.t(en, if fr.is_empty() { en } else { fr }), p)?;
        Some(format!("{p}: {}", crate::app::clip(d, MAX_DESCRIPTION)))
    });
    egui::Area::new(id)
        .order(egui::Order::Tooltip)
        .fixed_pos(pos + vec2(0.0, 4.0))
        .interactable(false)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_max_width(480.0);
                let r = ui.label(job);
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &f.signature));
                if let Some(d) = doc {
                    ui.label(RichText::new(d).size(11.5).color(t.text_dim));
                }
            });
        });
}

/// The tooltip of the function under the pointer in an editor drawn as `galley` at `at`: its
/// signature and its description.
pub(crate) fn hover_ui(
    response: &egui::Response,
    look: &Lookup<'_>,
    galley: &Arc<Galley>,
    at: egui::Pos2,
    l: Lang,
) {
    let Some(p) = response.hover_pos() else { return };
    let c = galley.cursor_from_pos(p - at).index.0;
    let byte = dax_text::byte_of_char(look.text, c);
    // the cursor is the gap nearest to the pointer: the name on either side of it
    let before = look
        .text
        .get(..byte)
        .and_then(|s| s.chars().next_back())
        .map_or(byte, |ch| byte - ch.len_utf8());
    let hit = [byte, before]
        .into_iter()
        .filter_map(|b| dax_text::function_at(look.text, b))
        .find(|(r, _)| {
            let x = |b: usize| galley.pos_from_cursor(CCursor::new(dax_text::char_of_byte(look.text, b)));
            let (from, to) = (x(r.start), x(r.end));
            from.union(to).translate(at.to_vec2()).contains(p)
        });
    let Some(f) = hit.and_then(|(_, name)| look.find(name)) else {
        return;
    };
    let text = crate::formula::function_detail(&f, l);
    response.clone().on_hover_ui_at_pointer(|ui| {
        ui.set_max_width(480.0);
        let mut lines = text.splitn(2, '\n');
        let signature = lines.next().unwrap_or("");
        ui.label(RichText::new(signature).font(crate::formula::mono()));
        if let Some(d) = lines.next() {
            ui.label(crate::app::clip(d, MAX_DESCRIPTION));
        }
    });
}

/// Both, for a code editor just drawn: the hover, and the signature at the cursor while it has
/// the keyboard and nothing is selected.
pub(crate) fn editor_ui(
    o: &egui::text_edit::TextEditOutput,
    look: &Lookup<'_>,
    focused: bool,
    id: Id,
    t: &Tokens,
    l: Lang,
) {
    hover_ui(&o.response.response, look, &o.galley, o.galley_pos, l);
    if let Some(r) = o.cursor_range.filter(|r| focused && r.is_empty()) {
        let c = r.primary.index.0;
        let at = o.galley.pos_from_cursor(CCursor::new(c)).left_bottom();
        let ctx = &o.response.response.ctx;
        let byte = dax_text::byte_of_char(look.text, c);
        signature_ui(
            ctx,
            id.with("signature"),
            look,
            byte,
            o.galley_pos + at.to_vec2(),
            t,
            l,
        );
    }
}
