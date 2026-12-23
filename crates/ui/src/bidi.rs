//! The app's own text with Hebrew or Arabic in it, in the order it is read: egui lays the parts of
//! a line from left to right whatever they are, so once a pass is over the texts painted in it are
//! laid out again, each line in its visual order ([`bicraft_render::bidi`]). Labels, buttons,
//! lists, menus and tooltips need nothing for it. A text box is left as egui draws it: its caret
//! and selection are placed on egui's own layout (docs/webui.md).
//!
//! Role: sort text (egui)

use std::collections::HashSet;
use std::ops::Range;
use std::sync::Arc;

use bicraft_render::bidi;
use egui::epaint::text::{ByteIndex, FontsView, LayoutJob, LayoutSection, TextWrapping};
use egui::text_edit::TextEditState;
use egui::{Galley, LayerId, Rect, Shape};

/// Added to egui with the fonts ([`crate::fonts::install`]).
pub(crate) struct Bidi;

impl egui::Plugin for Bidi {
    fn debug_name(&self) -> &'static str {
        "bidi"
    }

    fn on_end_pass(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx();
        // each layer once: a text put in order twice would be in the wrong one again
        let mut layers: HashSet<LayerId> = ctx.memory(|m| m.layer_ids().collect());
        ctx.viewport(|v| layers.extend(v.this_pass.widgets.layer_ids()));
        for layer in layers {
            let found: Vec<(usize, Shape)> = ctx.graphics(|g| {
                let shapes = g.get(layer).into_iter().flat_map(|l| l.all_entries());
                shapes
                    .enumerate()
                    .filter(|(_, s)| any_reorders(&s.shape))
                    .map(|(i, s)| (i, s.shape.clone()))
                    .collect()
            });
            if found.is_empty() {
                continue;
            }
            let boxes = text_boxes(ctx, layer);
            for (i, mut shape) in found {
                ctx.fonts_mut(|f| reorder(f, &mut shape, &boxes));
                ctx.graphics_mut(|g| {
                    g.entry(layer)
                        .mutate_shape(egui::layers::ShapeIdx(i), |s| s.shape = shape);
                });
            }
        }
    }
}

fn any_reorders(shape: &Shape) -> bool {
    match shape {
        Shape::Text(t) => bidi::reorders(t.galley.text()),
        Shape::Vec(v) => v.iter().any(any_reorders),
        _ => false,
    }
}

/// Where the text boxes of `layer` are.
fn text_boxes(ctx: &egui::Context, layer: LayerId) -> Vec<Rect> {
    let widgets: Vec<_> = ctx.viewport(|v| {
        let of_layer = v.this_pass.widgets.get_layer(layer);
        of_layer.map(|w| (w.id, w.rect)).collect()
    });
    widgets
        .into_iter()
        .filter(|(id, _)| TextEditState::load(ctx, *id).is_some())
        .map(|(_, rect)| rect)
        .collect()
}

fn reorder(fonts: &mut FontsView<'_>, shape: &mut Shape, boxes: &[Rect]) {
    match shape {
        Shape::Vec(v) => v.iter_mut().for_each(|s| reorder(fonts, s, boxes)),
        Shape::Text(t) if !t.galley.rows.is_empty() && bidi::reorders(t.galley.text()) => {
            let at = t.visual_bounding_rect();
            if !selected(&t.galley) && !boxes.iter().any(|b| b.intersects(at)) {
                t.galley = visual(fonts, &t.galley);
            }
        }
        _ => {}
    }
}

/// Whether a part of the text is selected: egui has painted the selection in the galley, at the
/// place its own layout gives it.
fn selected(galley: &Galley) -> bool {
    let vertices: usize = galley.rows.iter().map(|r| r.visuals.mesh.vertices.len()).sum();
    vertices != galley.num_vertices
}

/// `galley` with each of its lines in visual order, wrapped and cut as it is read.
fn visual(fonts: &mut FontsView<'_>, galley: &Galley) -> Arc<Galley> {
    let job = &*galley.job;
    let mut out = LayoutJob {
        wrap: TextWrapping::no_max_width(),
        first_row_min_height: job.first_row_min_height,
        halign: job.halign,
        round_output_to_gui: job.round_output_to_gui,
        keep_trailing_whitespace: job.keep_trailing_whitespace,
        ..LayoutJob::default()
    };
    let mut paragraphs: Vec<Range<usize>> = Vec::new();
    if job.break_on_newline {
        let mut start = 0;
        for p in job.text.split('\n') {
            paragraphs.push(start..start + p.len());
            start += p.len() + 1;
        }
    } else {
        paragraphs.push(0..job.text.len());
    }
    // every paragraph on a line of its own: nothing to measure
    let whole = !galley.elided && galley.rows.len() == paragraphs.len();
    let mut rows = 0;
    'text: for (i, p) in paragraphs.iter().enumerate() {
        let direction = bidi::paragraph(job.text.get(p.clone()).unwrap_or(""));
        let mut at = p.start;
        loop {
            if rows > 0 {
                // the line's end takes the format of what it follows
                append(&mut out, job, at.saturating_sub(1), "\n", 0.0);
            }
            rows += 1;
            let last_row = rows >= job.wrap.max_rows;
            let end = if whole {
                p.end
            } else {
                row_end(fonts, job, at..p.end)
            };
            let cut = last_row && (end < p.end || i + 1 < paragraphs.len());
            let line = if cut {
                elided(fonts, job, at..p.end)
            } else {
                part(job, at..end, None)
            };
            append_visual(&mut out, &line, direction);
            if last_row {
                break 'text;
            }
            at = end;
            if at >= p.end {
                break;
            }
        }
    }
    fonts.layout_job(out)
}

/// The section of `job` that byte `at` is in, else the last one.
fn section(job: &LayoutJob, at: usize) -> Option<&LayoutSection> {
    let holds = |s: &&LayoutSection| s.byte_range.start.0 <= at && at < s.byte_range.end.0;
    job.sections.iter().find(holds).or(job.sections.last())
}

/// Adds `text` to `out` in a section of its own (egui shapes each apart), in the format byte `at`
/// of `job` has.
fn append(out: &mut LayoutJob, job: &LayoutJob, at: usize, text: &str, leading_space: f32) {
    let Some(from) = section(job, at) else { return };
    let start = out.text.len();
    out.text.push_str(text);
    let mut format = from.format.clone();
    // the margins of a background are those of the whole section
    if at != from.byte_range.start.0 {
        format.background_margin.left = 0;
    }
    if at + text.len() < from.byte_range.end.0 {
        format.background_margin.right = 0;
    }
    out.sections.push(LayoutSection {
        leading_space,
        ..LayoutSection::new(ByteIndex(start)..ByteIndex(out.text.len()), format)
    });
}

/// Bytes `range` of `job` on one line, `end` after them.
fn part(job: &LayoutJob, range: Range<usize>, end: Option<char>) -> LayoutJob {
    let mut out = LayoutJob {
        text: job.text.get(range.clone()).unwrap_or("").to_string(),
        wrap: TextWrapping::no_max_width(),
        break_on_newline: false,
        ..LayoutJob::default()
    };
    for s in &job.sections {
        let (a, b) = (s.byte_range.start.0, s.byte_range.end.0);
        let (start, stop) = (a.max(range.start), b.min(range.end));
        if start < stop {
            out.sections.push(LayoutSection {
                leading_space: if start == a { s.leading_space } else { 0.0 },
                ..LayoutSection::new(
                    ByteIndex(start - range.start)..ByteIndex(stop - range.start),
                    s.format.clone(),
                )
            });
        }
    }
    if let Some(c) = end {
        out.text.push(c);
        let len = ByteIndex(out.text.len());
        match (out.sections.last_mut(), section(job, range.start)) {
            (Some(s), _) => s.byte_range.end = len,
            (None, Some(s)) => out
                .sections
                .push(LayoutSection::new(ByteIndex(0)..len, s.format.clone())),
            (None, None) => out.text.clear(),
        }
    }
    out
}

fn width(fonts: &mut FontsView<'_>, line: LayoutJob) -> f32 {
    fonts.layout_job(line).intrinsic_size().x
}

/// The end of the longest start of `range` that fits the width of `job`, `end` after it.
fn longest(fonts: &mut FontsView<'_>, job: &LayoutJob, range: &Range<usize>, end: Option<char>) -> usize {
    let text = job.text.get(range.clone()).unwrap_or("");
    let ends: Vec<usize> = text
        .char_indices()
        .map(|(i, c)| range.start + i + c.len_utf8())
        .collect();
    let mut fits = |n: usize| {
        let stop = n.checked_sub(1).and_then(|i| ends.get(i)).copied();
        width(fonts, part(job, range.start..stop.unwrap_or(range.start), end)) <= job.effective_wrap_width()
    };
    // `lo` characters fit; past a first guess doubled until it does not, `hi` + 1 do not
    let (mut lo, mut step) = (0, 32);
    while lo + step <= ends.len() && fits(lo + step) {
        lo += step;
        step *= 2;
    }
    let mut hi = (lo + step - 1).min(ends.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(mid) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let last = lo.checked_sub(1).and_then(|i| ends.get(i));
    last.copied().unwrap_or(range.start)
}

/// Where the line that starts `range` ends: after the last space that fits (egui gives the space
/// a line ends with its room), else inside a word, after one character at least.
fn row_end(fonts: &mut FontsView<'_>, job: &LayoutJob, range: Range<usize>) -> usize {
    let end = longest(fonts, job, &range, None);
    let text = job.text.get(range.start..end).unwrap_or("");
    if end >= range.end || job.wrap.break_anywhere && end > range.start {
        return end;
    }
    let first = job.text.get(range.clone()).and_then(|t| t.chars().next());
    match text.rfind(' ') {
        Some(i) => range.start + i + 1,
        None => end.max(range.start + first.map_or(1, char::len_utf8)),
    }
}

/// The last line `job` has room for, cut with its overflow character.
fn elided(fonts: &mut FontsView<'_>, job: &LayoutJob, range: Range<usize>) -> LayoutJob {
    let end = job.wrap.overflow_character;
    let stop = longest(fonts, job, &range, end);
    part(job, range.start..stop, end)
}

/// Adds `line` to `out` in visual order.
fn append_visual(out: &mut LayoutJob, line: &LayoutJob, direction: Option<bool>) {
    for run in bidi::visual_runs(&line.text, direction) {
        // the pieces of the run, cut where the format changes
        let mut parts: Vec<Range<usize>> = Vec::new();
        for piece in bidi::pieces(&line.text, &run) {
            let at = parts.len();
            for s in &line.sections {
                let start = s.byte_range.start.0.max(piece.start);
                let end = s.byte_range.end.0.min(piece.end);
                if start < end {
                    parts.push(start..end);
                }
            }
            if run.right_to_left {
                parts.get_mut(at..).unwrap_or_default().reverse();
            }
        }
        for r in parts {
            let text = line.text.get(r.clone()).unwrap_or("").replace('\n', " ");
            let space = section(line, r.start)
                .filter(|s| s.byte_range.start.0 == r.start)
                .map_or(0.0, |s| s.leading_space);
            let alone = text.chars().count() == 1;
            match text.chars().next() {
                Some(c) if alone && run.right_to_left => {
                    let c = bidi::mirrored(c);
                    append(out, line, r.start, c.encode_utf8(&mut [0; 4]), space);
                }
                _ => append(out, line, r.start, &text, space),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use bicraft_render::fallback::stand_in_each;
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    use egui::{Align, FontData, FontFamily, FontId, Label, RichText, TextEdit, TextWrapMode};
    use egui_kittest::Harness;

    use super::*;

    const LETTERS: [(char, char); 6] = [
        ('א', 'a'),
        ('ב', 'b'),
        ('ג', 'c'),
        ('ד', 'd'),
        ('۱', '1'),
        ('۳', '3'),
    ];

    /// A window of the app's fonts, with a face for [`LETTERS`].
    fn window<'a>(mut show: impl FnMut(&mut egui::Ui) + 'a) -> Harness<'a> {
        let mut started = false;
        let mut h = Harness::builder()
            .with_size(egui::vec2(600.0, 400.0))
            .build_ui(move |ui| {
                if !started {
                    started = true;
                    crate::fonts::install(ui.ctx());
                    ui.ctx().add_font(FontInsert {
                        name: "letters".into(),
                        data: FontData::from_owned(stand_in_each("Letters", &LETTERS).unwrap()),
                        families: vec![InsertFontFamily {
                            family: FontFamily::Proportional,
                            priority: FontPriority::Lowest,
                        }],
                    });
                    ui.ctx().request_repaint();
                } else {
                    show(ui);
                }
            });
        for _ in 0..4 {
            h.step();
        }
        h
    }

    fn texts(h: &Harness<'_>) -> Vec<Arc<Galley>> {
        fn add(shape: &Shape, out: &mut Vec<Arc<Galley>>) {
            match shape {
                Shape::Text(t) => out.push(Arc::clone(&t.galley)),
                Shape::Vec(v) => v.iter().for_each(|s| add(s, out)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        h.output().shapes.iter().for_each(|s| add(&s.shape, &mut out));
        out
    }

    /// The lines of a text as they are drawn, from left to right.
    fn lines(galley: &Galley) -> Vec<String> {
        let line = |row: &egui::epaint::text::PlacedRow| {
            let mut glyphs: Vec<_> = row.glyphs.iter().filter(|g| g.advance_width > 0.0).collect();
            glyphs.sort_by(|a, b| a.pos.x.total_cmp(&b.pos.x));
            glyphs
                .iter()
                .map(|g| LETTERS.iter().find(|l| l.0 == g.chr).map_or(g.chr, |l| l.1))
                .collect::<String>()
        };
        galley.rows.iter().map(line).collect()
    }

    #[test]
    fn labels_and_buttons_are_drawn_in_visual_order() {
        let cases = [
            ("אב גד", "dc ba"),
            ("אב 2026", "2026 ba"),
            ("Sales אב 2026", "Sales 2026 ba"),
            ("אב (גד) Net 12.5%", "Net 12.5% (dc) ba"),
            ("אב ۱۳", "13 ba"),
            ("Net (12)", "Net (12)"),
        ];
        let h = window(|ui| {
            for (text, _) in cases {
                ui.label(text);
                let _ = ui.button(text);
                let _ = ui.selectable_label(true, RichText::new(text).strong());
            }
        });
        let drawn: Vec<String> = texts(&h).iter().flat_map(|g| lines(g)).collect();
        let want: Vec<&str> = cases.iter().flat_map(|c| [c.1; 3]).collect();
        assert_eq!(drawn, want);
    }

    /// Where a label wraps or is cut, the text read first stays, and its lines are ordered.
    #[test]
    fn labels_wrap_and_are_cut_as_they_are_read() {
        let text = "אב גד 2026 אב Net";
        let h = window(|ui| {
            let wide = |ui: &egui::Ui, t: &str| {
                let font = FontId::proportional(14.0);
                ui.ctx()
                    .fonts_mut(|f| f.layout_no_wrap(t.into(), font, egui::Color32::BLACK).size().x)
            };
            let label = |mode| Label::new(RichText::new(text).size(14.0)).wrap_mode(mode);
            let half = wide(ui, "אב גד 2026 ") + 2.0;
            ui.allocate_ui(egui::vec2(half, 80.0), |ui| ui.add(label(TextWrapMode::Wrap)));
            let cut = wide(ui, "אב גד 20…") + 2.0;
            ui.allocate_ui(egui::vec2(cut, 20.0), |ui| ui.add(label(TextWrapMode::Truncate)));
        });
        let drawn: Vec<Vec<String>> = texts(&h).iter().map(|g| lines(g)).collect();
        let trimmed: Vec<Vec<&str>> = drawn
            .iter()
            .map(|g| g.iter().map(|l| l.trim()).collect())
            .collect();
        assert_eq!(trimmed, [vec!["2026 dc ba", "Net ba"], vec!["…20 dc ba"]]);
    }

    /// The formats of a text follow its words, and it keeps its lines and its room.
    #[test]
    fn a_text_of_two_colours_keeps_them() {
        use egui::Color32;
        let mut job = LayoutJob::default();
        let format = |color| egui::TextFormat::simple(FontId::proportional(14.0), color);
        job.append("אב (ג", 0.0, format(Color32::RED));
        job.append("ד)\n\nNet גד", 0.0, format(Color32::BLUE));
        job.halign = Align::Center;
        let h = window(move |ui| {
            let plain = ui.ctx().fonts_mut(|f| f.layout_job(job.clone()));
            ui.painter()
                .galley(egui::pos2(300.0, 20.0), plain, Color32::BLACK);
        });
        let texts = texts(&h);
        let [galley] = texts.as_slice() else {
            panic!("one text: {}", texts.len())
        };
        assert_eq!(lines(galley), ["(dc) ba", "", "Net dc"]);
        let color = |c: char| {
            let row = galley.rows.iter().find(|r| r.glyphs.iter().any(|g| g.chr == c))?;
            let g = row.glyphs.iter().find(|g| g.chr == c)?;
            let v = row.visuals.mesh.vertices.get(g.first_vertex as usize)?;
            Some(v.color)
        };
        assert_eq!(color('ג'), Some(Color32::RED));
        assert_eq!(color('ד'), Some(Color32::BLUE));
        assert!(galley.rect.center().x.abs() < 1.0, "{:?}", galley.rect);
    }

    /// A text box keeps the layout its caret is placed on; a label in another place does not.
    #[test]
    fn a_text_box_is_left_as_egui_draws_it() {
        let mut typed = "אב 2026".to_string();
        let h = window(move |ui| {
            let name = ui.label("אב 2026").id;
            ui.add(TextEdit::singleline(&mut typed)).labelled_by(name);
        });
        let drawn: Vec<String> = texts(&h).iter().flat_map(|g| lines(g)).collect();
        assert_eq!(drawn, ["2026 ba", "ba 2026"]);
    }

    /// What egui's own layout does to a caret in such a text, the reason text boxes are left
    /// alone: when this fails, egui has changed and they can be looked at again.
    #[test]
    fn egui_counts_more_characters_than_a_right_to_left_word_has() {
        let h = window(|ui| {
            ui.label("x");
        });
        let count = |t: &str| {
            let font = FontId::proportional(14.0);
            let galley = h
                .ctx
                .fonts_mut(|f| f.layout_no_wrap(t.into(), font, egui::Color32::BLACK));
            galley.rows.iter().map(|r| r.glyphs.len()).sum::<usize>()
        };
        assert_eq!(count("abcd"), 4);
        assert!(count("אבגד") > 4);
    }
}
