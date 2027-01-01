//! The laid-out text of a code editor, kept from one frame to the next: nothing is coloured, copied or hashed
//! again while the text stays the same, and an edit lays out the lines it changed only. egui's own cache asks
//! for the whole job at every frame, with one section per run of a colour.
//!
//! Role: cache layout (ui)

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use egui::text::{LayoutJob, LayoutSection};
use egui::{Color32, Galley, Ui};

/// A text laid out, and what of it can be used again.
#[derive(Debug, Clone)]
pub struct LaidText {
    /// What the text, its width and its colours were ([`layout`]'s `key`).
    key: u64,
    galley: Arc<Galley>,
    /// Its lines, by what they were laid out from.
    lines: HashMap<u64, Arc<Galley>>,
    /// A word egui laid out in the same frame. egui gives the same one back until it starts its fonts again:
    /// the letters are then at other places of their picture, and nothing kept is good.
    fonts: Arc<Galley>,
    /// The lines laid out for the last change.
    fresh: usize,
}

impl LaidText {
    /// The job of the text, its colours in its sections.
    pub fn job(&self) -> &LayoutJob {
        &self.galley.job
    }

    /// The lines the last change had laid out.
    pub fn fresh(&self) -> usize {
        self.fresh
    }
}

/// The text `job` gives, laid out: the one `kept` while `key` says nothing changed.
pub fn layout(
    ui: &Ui,
    kept: &mut Option<LaidText>,
    key: u64,
    job: impl FnOnce() -> LayoutJob,
) -> Arc<Galley> {
    let mark = LayoutJob::simple_singleline("Aa".into(), crate::formula::mono(), Color32::PLACEHOLDER);
    let fonts = ui.fonts_mut(|f| f.layout_job(mark));
    if kept.as_ref().is_some_and(|k| !Arc::ptr_eq(&k.fonts, &fonts)) {
        *kept = None;
    }
    if let Some(k) = kept.as_ref().filter(|k| k.key == key) {
        return Arc::clone(&k.galley);
    }
    let before = kept.take().map(|k| k.lines).unwrap_or_default();
    let job = job();
    let mut lines = HashMap::new();
    let mut fresh = 0;
    // a text cut after some rows is short: egui lays it out whole
    let galley = if job.break_on_newline && job.wrap.max_rows == usize::MAX && job.text.contains('\n') {
        let mut parts = Vec::new();
        for line in split(&job) {
            let mut h = DefaultHasher::new();
            line.hash(&mut h);
            let h = h.finish();
            let g = lines.get(&h).or_else(|| before.get(&h)).cloned();
            let g = g.unwrap_or_else(|| {
                fresh += 1;
                ui.fonts_mut(|f| f.layout_job(line))
            });
            lines.insert(h, Arc::clone(&g));
            parts.push(g);
        }
        let ppp = ui.ctx().pixels_per_point();
        Arc::new(Galley::concat(Arc::new(job), &parts, ppp))
    } else {
        fresh += 1;
        ui.fonts_mut(|f| f.layout_job(job))
    };
    *kept = Some(LaidText {
        key,
        galley: Arc::clone(&galley),
        lines,
        fonts,
        fresh,
    });
    galley
}

/// The lines of `job`, each a job of its own. A line break that ends the text stays with its last line, which
/// is then followed by an empty one.
fn split(job: &LayoutJob) -> Vec<LayoutJob> {
    let mut out = Vec::new();
    let mut first = 0;
    let mut start = 0;
    let len = job.text.len();
    while start < len {
        let rest = job.text.get(start..).unwrap_or("");
        let mut end = rest.find('\n').map_or(len, |i| start + i);
        if end + 1 == len {
            end = len;
        }
        let mut line = LayoutJob {
            text: job.text.get(start..end).unwrap_or("").to_string(),
            wrap: job.wrap,
            sections: Vec::new(),
            break_on_newline: true,
            halign: job.halign,
            justify: job.justify,
            first_row_min_height: if start == 0 { job.first_row_min_height } else { 0.0 },
            round_output_to_gui: job.round_output_to_gui,
            keep_trailing_whitespace: job.keep_trailing_whitespace,
        };
        for s in job.sections.iter().skip(first) {
            let (from, to) = (s.byte_range.start.0, s.byte_range.end.0);
            if to <= start {
                first += 1;
                continue;
            }
            if from > end {
                break;
            }
            let at = |x: usize| egui::text::ByteIndex(x.clamp(start, end) - start);
            line.sections.push(LayoutSection {
                leading_space: if from >= start { s.leading_space } else { 0.0 },
                wrap_indent: s.wrap_indent,
                byte_range: at(from)..at(to),
                format: s.format.clone(),
            });
        }
        out.push(line);
        start = end + 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `text` as the formula bar colours it.
    fn job(ui: &Ui, text: &str) -> LayoutJob {
        crate::formula::job(text, &crate::theme::Tokens::get(ui.ctx()), None, 300.0)
    }

    /// Runs `f` in a frame of `ctx`.
    fn frame(ctx: &egui::Context, mut f: impl FnMut(&mut Ui)) {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| f(ui));
        out.textures_delta.clear();
    }

    #[test]
    fn a_text_is_laid_out_as_egui_does() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        for text in [
            "",
            "SUM ( Sales[Amount] )",
            "VAR a = 1\nRETURN a",
            "\n\nVAR a = \"text over\ntwo lines\" -- note\n\n  RETURN a + 1000000000000000 + 2000000000000000 + 3000000\n",
            "\n",
            "a\n",
            "é\n/* a comment\n on lines */ [é à]",
        ] {
            frame(&ctx, |ui| {
                let own = layout(ui, &mut None, 1, || job(ui, text));
                let whole = job(ui, text);
                let egui = ui.fonts_mut(|f| f.layout_job(whole));
                assert_eq!(own.text(), egui.text());
                assert_eq!(own.rect, egui.rect, "{text:?}");
                assert_eq!(own.rows, egui.rows, "{text:?}");
            });
        }
    }

    #[test]
    fn a_frame_without_a_change_costs_nothing_and_an_edit_its_line() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let lines: Vec<String> = (0..500).map(|i| format!("+ {i} // line {i}")).collect();
        let text = lines.join("\n");
        let mut kept = None;
        let mut first = None;
        frame(&ctx, |ui| {
            first = Some(layout(ui, &mut kept, 1, || job(ui, &text)))
        });
        assert_eq!(kept.as_ref().unwrap().fresh(), 500);
        for _ in 0..3 {
            frame(&ctx, |ui| {
                let again = layout(ui, &mut kept, 1, || panic!("coloured again"));
                assert!(Arc::ptr_eq(&again, first.as_ref().unwrap()));
            });
        }
        let edited = text.replacen("line 250", "line two hundred and fifty", 1);
        frame(&ctx, |ui| {
            let g = layout(ui, &mut kept, 2, || job(ui, &edited));
            assert_eq!(g.text(), edited);
        });
        assert_eq!(kept.as_ref().unwrap().fresh(), 1, "the line changed only");
        // the fonts drawn at another size: the letters are elsewhere in their picture
        ctx.set_pixels_per_point(2.0);
        frame(&ctx, |_| {});
        frame(&ctx, |ui| {
            layout(ui, &mut kept, 2, || job(ui, &edited));
        });
        assert_eq!(kept.as_ref().unwrap().fresh(), 500);
    }
}
