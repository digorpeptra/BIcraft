//! Folding the blocks of a DAX editor (the formula bar, the DAX query view): a `VAR`, what stands between two
//! brackets, a comment, a query's `MEASURE`, `FUNCTION` or `EVALUATE`, when it goes over several lines. A
//! chevron beside its first line folds it, as Ctrl+Shift+[ does from inside it; Ctrl+Shift+] unfolds. What
//! is folded stays in the text: its lines have no height, and it unfolds when the cursor goes there. View state only:
//! nothing of it is saved.
//! Role: interact expression (ui)

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;

use bicraft_daxlang::{self as dax_text, Class};
use egui::text::{ByteIndex, CCursor, LayoutJob, LayoutSection};
use egui::{Color32, Galley, Id, Key, Pos2, Rect, Sense, Stroke, Ui, WidgetInfo, pos2, vec2};

use crate::i18n::Lang;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};

/// The room the chevrons take at the left of the text.
pub const GUTTER: f32 = 16.0;

/// Lines that fold under their first one (0-based; both ends hidden when folded).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Region {
    pub head: usize,
    pub first: usize,
    pub last: usize,
}

/// What is folded of a text.
#[derive(Debug, Clone, Default)]
pub struct Folding {
    /// What the text is of: another formula starts with everything in sight.
    of: u64,
    text: u64,
    /// The lines of the text, hashed: what an edit leaves in place is found by them.
    lines: Vec<u64>,
    regions: Vec<Region>,
    folded: BTreeSet<usize>,
}

fn hash_of<T: Hash + ?Sized>(x: &T) -> u64 {
    let mut h = DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

/// Where each line of `text` starts.
fn starts(text: &str) -> Vec<usize> {
    std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i.saturating_add(1)))
        .collect()
}

/// A block open while the text is read.
struct Open {
    line: usize,
    depth: usize,
    kind: Kind,
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Bracket,
    Var,
    /// A definition or a statement of a query.
    Part,
}

/// The blocks of `text` that go over several lines, one at most for a first line: the longest.
pub fn regions(text: &str) -> Vec<Region> {
    if !text.contains('\n') {
        return Vec::new();
    }
    let starts = starts(text);
    let line_of = |b: usize| starts.partition_point(|s| *s <= b).saturating_sub(1);
    let mut out: Vec<Region> = Vec::new();
    let mut add = |head: usize, last: usize| {
        if last > head {
            out.push(Region {
                head,
                first: head.saturating_add(1),
                last,
            });
        }
    };
    let mut open: Vec<Open> = Vec::new();
    let mut depth = 0usize;
    // the line of the last word, bracket or name read
    let mut before = 0usize;
    for (r, class) in dax_text::pieces(text) {
        let Some(s) = text.get(r.clone()) else { continue };
        if class == Class::Comment {
            add(line_of(r.start), line_of(r.end.saturating_sub(1).max(r.start)));
            continue;
        }
        if s.trim().is_empty() {
            continue;
        }
        let line = line_of(r.start);
        match (class, s) {
            (Class::Operator, "(" | "{") => {
                open.push(Open {
                    line,
                    depth,
                    kind: Kind::Bracket,
                });
                depth = depth.saturating_add(1);
            }
            (Class::Operator, ")" | "}") => {
                depth = depth.saturating_sub(1);
                while let Some(o) = open.pop() {
                    if o.kind != Kind::Bracket {
                        add(o.line, before);
                        continue;
                    }
                    // a bracket that starts its line stays in sight
                    let own = starts.get(line).and_then(|a| text.get(*a..r.start));
                    let alone = own.is_some_and(|x| x.trim().is_empty());
                    add(o.line, if alone { line.saturating_sub(1) } else { line });
                    break;
                }
            }
            (Class::Keyword, w) => {
                let w = w.to_ascii_uppercase();
                let kind = match w.as_str() {
                    "VAR" => Some(Kind::Var),
                    "MEASURE" | "FUNCTION" | "EVALUATE" if depth == 0 => Some(Kind::Part),
                    _ => None,
                };
                let ends = |o: &Open| {
                    o.depth == depth
                        && match w.as_str() {
                            "VAR" | "RETURN" => o.kind == Kind::Var,
                            "MEASURE" | "FUNCTION" | "EVALUATE" | "DEFINE" | "COLUMN" | "TABLE" => {
                                depth == 0 && o.kind != Kind::Bracket
                            }
                            _ => false,
                        }
                };
                while open.last().is_some_and(ends) {
                    if let Some(o) = open.pop() {
                        add(o.line, before);
                    }
                }
                if let Some(kind) = kind {
                    open.push(Open { line, depth, kind });
                }
            }
            _ => {}
        }
        before = line_of(r.end.saturating_sub(1).max(r.start));
    }
    for o in open.into_iter().filter(|o| o.kind != Kind::Bracket) {
        add(o.line, before);
    }
    out.sort_by_key(|r| (r.head, std::cmp::Reverse(r.last)));
    out.dedup_by_key(|r| r.head);
    out
}

impl Folding {
    /// The blocks of the text last followed.
    pub fn regions(&self) -> &[Region] {
        &self.regions
    }

    /// The text is now that of `of`: another one than before has nothing folded.
    pub fn shows(&mut self, of: &impl Hash) {
        let of = hash_of(of);
        if self.of != of {
            *self = Folding {
                of,
                ..Folding::default()
            };
        }
    }

    /// Follows an edit: what is folded above and below it stays so.
    pub fn follow(&mut self, text: &str) {
        let now = hash_of(text);
        if self.text == now && !self.lines.is_empty() {
            return;
        }
        let lines: Vec<u64> = text.split('\n').map(hash_of).collect();
        if !self.folded.is_empty() {
            let same = |a: &mut dyn Iterator<Item = &u64>, b: &mut dyn Iterator<Item = &u64>| {
                a.zip(b).take_while(|(x, y)| x == y).count()
            };
            let above = same(&mut self.lines.iter(), &mut lines.iter());
            let below = same(&mut self.lines.iter().rev(), &mut lines.iter().rev());
            let from = self.lines.len().saturating_sub(below);
            self.folded = std::mem::take(&mut self.folded)
                .into_iter()
                .filter_map(|h| match () {
                    _ if h < above || self.lines.len() == lines.len() => Some(h),
                    _ if h >= from => h.saturating_add(lines.len()).checked_sub(self.lines.len()),
                    // (its first line is among those changed)
                    _ => None,
                })
                .collect();
        }
        self.regions = regions(text);
        let heads: BTreeSet<usize> = self.regions.iter().map(|r| r.head).collect();
        self.folded.retain(|h| heads.contains(h));
        self.lines = lines;
        self.text = now;
    }

    /// Whether line `line` is folded away.
    pub fn hides(&self, line: usize) -> bool {
        let mut folded = self.regions.iter().filter(|r| self.folded.contains(&r.head));
        folded.any(|r| r.first <= line && line <= r.last)
    }

    /// The bytes of `text` folded away, each stretch from the start of a line to the end of another.
    pub fn hidden(&self, text: &str) -> Vec<Range<usize>> {
        if self.folded.is_empty() {
            return Vec::new();
        }
        let starts = starts(text);
        self.regions
            .iter()
            .filter(|r| self.folded.contains(&r.head))
            .filter_map(|r| {
                let end = r.last.checked_add(1).and_then(|n| starts.get(n));
                Some(*starts.get(r.first)?..end.copied().unwrap_or(text.len()))
            })
            .collect()
    }

    /// Unfolds what hides byte `at` of `text`: the cursor is there, or goes there.
    pub fn show(&mut self, text: &str, at: usize) -> bool {
        self.follow(text);
        if self.folded.is_empty() {
            return false;
        }
        let line = line_at(text, at);
        let over: Vec<usize> = self
            .regions
            .iter()
            .filter(|r| self.folded.contains(&r.head) && r.first <= line && line <= r.last)
            .map(|r| r.head)
            .collect();
        for h in &over {
            self.folded.remove(h);
        }
        !over.is_empty()
    }

    /// Folds or unfolds the block that starts at line `head`.
    pub fn toggle(&mut self, head: usize) {
        if !self.folded.remove(&head) && self.regions.iter().any(|r| r.head == head) {
            self.folded.insert(head);
        }
    }

    /// Folds the innermost block around byte `at` of `text` that is not yet, or unfolds the one that starts
    /// there (`fold` false). Returns whether something changed.
    pub fn at_cursor(&mut self, text: &str, at: usize, fold: bool) -> bool {
        self.follow(text);
        let line = line_at(text, at);
        if !fold {
            return self.folded.remove(&line);
        }
        let around = self
            .regions
            .iter()
            .filter(|r| r.head <= line && line <= r.last && !self.folded.contains(&r.head))
            .max_by_key(|r| r.head)
            .map(|r| r.head);
        around.is_some_and(|h| self.folded.insert(h))
    }

    /// Where the cursor goes when byte `at` is folded away: the end of the line that stands for it.
    pub fn out_of(&self, text: &str, at: usize) -> Option<usize> {
        let line = line_at(text, at);
        let over = self
            .regions
            .iter()
            .filter(|r| self.folded.contains(&r.head) && r.first <= line && line <= r.last)
            .map(|r| r.head)
            .min()?;
        starts(text)
            .get(over.checked_add(1)?)
            .map(|s| s.saturating_sub(1))
    }

    /// Takes Ctrl+Shift+[ and Ctrl+Shift+] while the editor has the keyboard, its cursor at byte `at` of
    /// `text`; the byte the cursor goes to when its line was folded away.
    pub fn keys(&mut self, ui: &Ui, text: &str, at: usize) -> Option<usize> {
        let both = |m: egui::Modifiers| m.command && m.shift && !m.alt;
        let take = |a, b| crate::formula::take_key(ui, a, both) || crate::formula::take_key(ui, b, both);
        let fold = take(Key::OpenBracket, Key::OpenCurlyBracket);
        let unfold = take(Key::CloseBracket, Key::CloseCurlyBracket);
        if !(fold || unfold) || !self.at_cursor(text, at, fold) {
            return None;
        }
        self.out_of(text, at)
    }
}

/// The line byte `at` of `text` is on.
fn line_at(text: &str, at: usize) -> usize {
    let bytes = text.as_bytes();
    let before = bytes.get(..at.min(bytes.len())).unwrap_or(bytes);
    before.iter().filter(|b| **b == b'\n').count()
}

/// What is folded away of `text`, the text an editor lays out: the one typed in this very frame too.
pub fn hidden_in(folding: &RefCell<Folding>, text: &str) -> Vec<Range<usize>> {
    match folding.try_borrow_mut() {
        Ok(mut f) => {
            f.follow(text);
            f.hidden(text)
        }
        Err(_) => Vec::new(),
    }
}

/// `job` with the bytes `hidden` given no height and no colour.
pub fn hide(job: &mut LayoutJob, hidden: &[Range<usize>]) {
    if hidden.is_empty() {
        return;
    }
    let mut cuts: Vec<usize> = hidden.iter().flat_map(|r| [r.start, r.end]).collect();
    cuts.sort_unstable();
    let mut out: Vec<LayoutSection> = Vec::with_capacity(job.sections.len());
    for s in std::mem::take(&mut job.sections) {
        let (mut from, to) = (s.byte_range.start.0, s.byte_range.end.0);
        let inside = cuts.iter().copied().filter(|c| *c > from && *c < to);
        for end in inside.chain([to]).collect::<Vec<_>>() {
            if end <= from && end != to {
                continue;
            }
            let mut part = s.clone();
            part.byte_range = ByteIndex(from)..ByteIndex(end);
            if from != s.byte_range.start.0 {
                part.leading_space = 0.0;
            }
            if hidden
                .iter()
                .any(|h| h.start <= from && end <= h.end && from < h.end)
            {
                part.format.line_height = Some(0.0);
                part.format.color = Color32::TRANSPARENT;
                part.format.background = Color32::TRANSPARENT;
                part.format.underline = Stroke::NONE;
            }
            out.push(part);
            from = end;
        }
    }
    job.sections = out;
}

/// The chevrons beside the blocks in sight, and the mark of those folded; the first line of the block one was
/// clicked for. `at`: where the text `galley` is drawn.
pub fn gutter(
    ui: &Ui,
    id: Id,
    folding: &RefCell<Folding>,
    text: &str,
    galley: &Galley,
    at: Pos2,
    l: Lang,
) -> Option<usize> {
    // (the text may have changed in this very frame)
    let _ = hidden_in(folding, text);
    let folding = folding.try_borrow().ok()?;
    let t = Tokens::get(ui.ctx());
    let starts = starts(text);
    let clip = ui.clip_rect();
    let mut clicked = None;
    // the regions and the starts are in order: the characters are counted once
    let (mut byte, mut chars) = (0usize, 0usize);
    for r in folding.regions() {
        let Some(start) = starts.get(r.head).copied() else {
            continue;
        };
        chars = chars.saturating_add(text.get(byte..start).map_or(0, |s| s.chars().count()));
        byte = start;
        if folding.hides(r.head) {
            continue;
        }
        let row = galley
            .pos_from_cursor(CCursor::new(chars))
            .translate(at.to_vec2());
        if row.max.y < clip.min.y || row.min.y > clip.max.y {
            continue;
        }
        let side = GUTTER - 4.0;
        let place = Rect::from_center_size(pos2(at.x - GUTTER / 2.0 - 1.0, row.center().y), vec2(side, side));
        let folded = folding.folded.contains(&r.head);
        // (the pointer's: from the keyboard, Ctrl+Shift+[ and ])
        let resp = ui.interact(place, id.with(("fold", r.head)), Sense::CLICK);
        let from = r.head.saturating_add(1);
        let to = r.last.saturating_add(1);
        let label = match folded {
            true => crate::tr!(
                l,
                "Unfold lines {from} to {to}",
                "Déplier les lignes {from} à {to}",
                from,
                to
            ),
            false => crate::tr!(
                l,
                "Fold lines {from} to {to}",
                "Replier les lignes {from} à {to}",
                from,
                to
            ),
        };
        resp.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, &label));
        ui.ctx()
            .accesskit_node_builder(resp.id, |n| n.set_expanded(!folded));
        let icon = match folded {
            true => Icon::ChevronRight,
            false => Icon::ChevronDown,
        };
        let ink = if resp.hovered() || folded {
            t.text
        } else {
            t.text_dim
        };
        icons::paint(ui.painter(), place.shrink(2.0), icon, ink, false);
        if folded {
            let end = text.get(start..).and_then(|s| s.find('\n')).unwrap_or(0);
            let width = text
                .get(start..start.saturating_add(end))
                .map_or(0, |s| s.chars().count());
            let line = galley.pos_from_cursor(CCursor::new(chars.saturating_add(width)));
            let line = line.translate(at.to_vec2());
            let n = r.last.saturating_sub(r.head);
            let mark = crate::trn!(l, n, ["{n} line", "{n} lines"], ["{n} ligne", "{n} lignes"]);
            let mark = format!("\u{2026} {mark}");
            let words = ui.painter().layout_no_wrap(mark, theme::font(11.0), t.text_dim);
            let left = pos2(line.max.x + 10.0, line.center().y - words.size().y / 2.0);
            let around = Rect::from_min_size(left, words.size()).expand2(vec2(5.0, 1.0));
            ui.painter().rect_filled(around, 4.0, t.hover);
            ui.painter().galley(left, words, t.text_dim);
        }
        if resp.on_hover_text(label).clicked() {
            clicked = Some(r.head);
        }
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "Total =\nVAR a =\n    CALCULATE (\n        SUM ( Sales[Amount] ),\n        ALL ( Sales )\n    )\nVAR b = 2\n/* one\n   two */\nRETURN\n    a + b";

    /// The lines of `text` in sight.
    fn seen(f: &Folding, text: &str) -> Vec<String> {
        let all = text.split('\n').enumerate();
        all.filter(|(i, _)| !f.hides(*i))
            .map(|(_, l)| l.trim().to_string())
            .collect()
    }

    #[test]
    fn blocks_are_variables_brackets_comments_and_the_parts_of_a_query() {
        let of = |t: &str| -> Vec<(usize, usize)> { regions(t).iter().map(|r| (r.head, r.last)).collect() };
        // the variable, its call (whose closing bracket stays in sight), the comment
        assert_eq!(of(TEXT), [(1, 5), (2, 4), (7, 8)]);
        assert_eq!(of("a = SUM ( Sales[Amount] )"), []);
        let query = "DEFINE\n\tMEASURE Sales[a] =\n\t\t1\n\tMEASURE Sales[b] =\n\t\tVAR x =\n\t\t\t2\n\t\tRETURN x\n\nEVALUATE\n\tROW ( \"(\", [a] )\n";
        assert_eq!(of(query), [(1, 2), (3, 6), (4, 5), (8, 9)]);
        // brackets that do not match, or stand in a text
        for bad in [
            "(\n(\n{\n",
            ")\n)\n",
            "\"(\n)\n",
            "VAR\nVAR\nRETURN\n)",
            "é (\n é\n)",
        ] {
            for r in regions(bad) {
                assert!(
                    r.head < r.last && r.last < bad.split('\n').count(),
                    "{bad:?}: {r:?}"
                );
            }
        }
    }

    #[test]
    fn what_is_folded_stays_folded_through_an_edit_elsewhere() {
        let mut f = Folding::default();
        f.follow(TEXT);
        f.toggle(1);
        assert_eq!(
            seen(&f, TEXT),
            [
                "Total =",
                "VAR a =",
                "VAR b = 2",
                "/* one",
                "two */",
                "RETURN",
                "a + b"
            ]
        );
        // two lines added above, then one below
        let more = TEXT.replacen("Total =", "Total =\n// a\n// b", 1);
        f.follow(&more);
        let more = format!("{more}\n    + 1");
        f.follow(&more);
        assert!(!f.hides(3) && f.hides(4) && f.hides(7) && !f.hides(8), "{f:?}");
        // the cursor goes in: it unfolds
        let at = more.find("ALL").unwrap();
        assert_eq!(f.out_of(&more, at), more.find("VAR a =").map(|i| i + 7));
        assert!(f.show(&more, at) && !f.hides(5));
        // from the cursor: the innermost block first, then the one around it
        assert!(f.at_cursor(&more, at, true) && f.hides(5) && !f.hides(4));
        assert!(f.at_cursor(&more, more.find("CALC").unwrap(), true) && f.hides(4));
        assert!(f.at_cursor(&more, more.find("VAR a").unwrap(), false) && !f.hides(4));
        // another formula has nothing folded
        f.shows(&"another");
        f.follow(TEXT);
        assert_eq!(seen(&f, TEXT).len(), TEXT.split('\n').count());
    }

    #[test]
    fn folded_lines_take_no_height_and_the_others_move_up() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let mut f = Folding::default();
        f.follow(TEXT);
        let mut heights = Vec::new();
        for folded in [false, true] {
            if folded {
                f.toggle(1);
            }
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut job = crate::formula::job(TEXT, &Tokens::get(ui.ctx()), None, 400.0);
                hide(&mut job, &f.hidden(TEXT));
                assert_eq!(job.text, TEXT);
                let g = crate::laid_text::layout(ui, &mut None, 1, || job);
                let y = |s: &str| {
                    let c = TEXT[..TEXT.find(s).unwrap()].chars().count();
                    g.pos_from_cursor(CCursor::new(c)).min.y
                };
                heights.push((y("VAR a"), y("VAR b"), g.size().y));
            });
            out.textures_delta.clear();
        }
        let (open, folded) = (heights[0], heights[1]);
        assert_eq!(open.0, folded.0, "what is above does not move");
        assert!(folded.1 < open.1 && folded.2 < open.2, "{heights:?}");
        // the line after the block follows its first one, as the next line of a text does
        assert!((folded.1 - folded.0 - open.0).abs() < 1.0, "{heights:?}");
    }
}
