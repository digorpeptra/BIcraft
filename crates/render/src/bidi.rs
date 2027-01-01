//! The order a line is drawn in when some of it is written from right to left (Hebrew, Arabic…):
//! the Unicode bidirectional algorithm (UAX #9, through `unicode-bidi`), for the report pages
//! ([`crate::FontBook`]) and for the app's own text (`crates/ui/src/bidi.rs`). Text is measured,
//! wrapped and cut as it is read; only then is each line put in the order it is drawn.
//!
//! Role: sort text

use std::borrow::Cow;
use std::ops::Range;

use unicode_bidi::{BidiClass, Direction, Level, ParagraphBidiInfo, bidi_class};

const LEFT_TO_RIGHT_MARK: char = '\u{200e}';
const RIGHT_TO_LEFT_MARK: char = '\u{200f}';

/// A part of a line drawn in one direction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    /// Its bytes in the line.
    pub range: Range<usize>,
    pub right_to_left: bool,
}

/// Whether `c` is written from right to left (Hebrew, Arabic, Syriac, Thaana, N'Ko and their
/// neighbours, their digits and marks included).
fn right_to_left(c: char) -> bool {
    matches!(u32::from(c), 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFE | 0x10800..=0x10FFF
        | 0x1E800..=0x1EFFF)
}

/// Whether the order `text` is drawn in can differ from the order it is read in. The other
/// functions of this module are only needed when it can.
pub fn reorders(text: &str) -> bool {
    !text.is_ascii()
        && text.chars().any(|c| {
            right_to_left(c) || matches!(c, RIGHT_TO_LEFT_MARK | '\u{202b}' | '\u{202e}' | '\u{2067}')
        })
}

/// The direction of a paragraph [`reorders`] is true of, from its first letter (`true`: from right
/// to left); `None` for any other text and for one without letters.
pub fn paragraph(text: &str) -> Option<bool> {
    if reorders(text) { first_letter(text) } else { None }
}

fn first_letter(text: &str) -> Option<bool> {
    match unicode_bidi::get_base_direction_full(text) {
        Direction::Ltr => Some(false),
        Direction::Rtl => Some(true),
        Direction::Mixed => None,
    }
}

/// A line cut from a paragraph of direction `paragraph` ([`paragraph`]): it starts with an
/// invisible mark when it would be read in the other direction on its own.
pub fn line_of(paragraph: Option<bool>, line: String) -> String {
    let mark = match paragraph {
        Some(true) if first_letter(&line) != Some(true) => RIGHT_TO_LEFT_MARK,
        Some(false) if first_letter(&line) == Some(true) => LEFT_TO_RIGHT_MARK,
        _ => return line,
    };
    format!("{mark}{line}")
}

/// `text` as a visual that reads from right to left draws it: one of several parts and no letters
/// (`1,234.50 ₪`, `10 - 20`) says no direction itself and takes the visual's, by an invisible mark.
pub(crate) fn in_turned(text: &str) -> Cow<'_, str> {
    if text.contains(char::is_whitespace) && first_letter(text).is_none() {
        Cow::Owned(format!("{RIGHT_TO_LEFT_MARK}{text}"))
    } else {
        Cow::Borrowed(text)
    }
}

/// `text` as a visual that reads from left to right draws it, whatever its first letter: Power BI
/// Desktop lays every text out from the left (docs/formats/reading-direction.md, *Texts of several
/// scripts*). `None`: it is drawn so already.
pub(crate) fn in_unturned(text: &str) -> Option<String> {
    (paragraph(text) == Some(true)).then(|| {
        // (the mark of a line cut from a paragraph read from the right says nothing here)
        let text = text.strip_prefix(RIGHT_TO_LEFT_MARK).unwrap_or(text);
        format!("{LEFT_TO_RIGHT_MARK}{text}")
    })
}

/// `text` without the mark of direction it was drawn with ([`in_turned`], [`in_unturned`], [`line_of`]).
pub(crate) fn unmarked(text: &str) -> &str {
    text.strip_prefix([LEFT_TO_RIGHT_MARK, RIGHT_TO_LEFT_MARK])
        .unwrap_or(text)
}

/// The runs of `line` from left to right, in a paragraph of direction `paragraph` (`None`: from
/// the line's first letter).
pub fn visual_runs(line: &str, paragraph: Option<bool>) -> Vec<Run> {
    if line.is_empty() {
        return Vec::new();
    }
    let level = paragraph.map(|rtl| if rtl { Level::rtl() } else { Level::ltr() });
    let mut info = ParagraphBidiInfo::new(line, level);
    signs(line, &mut info.levels);
    let (levels, runs) = info.visual_runs(0..line.len());
    runs.into_iter()
        .map(|range| Run {
            right_to_left: levels.get(range.start).is_some_and(Level::is_rtl),
            range,
        })
        .collect()
}

/// Keeps the sign of a number at its left (`-1.50 ج.م.`): on its own the algorithm takes a sign that
/// no digit comes before for punctuation, and in a text read from right to left puts it after the
/// digits. CLDR's Arabic and Hebrew number patterns hold an invisible mark for the same reason.
fn signs(line: &str, levels: &mut [Level]) {
    let mut before = None;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let starts = !before.is_some_and(char::is_alphanumeric);
        before = Some(c);
        let (true, '-' | '+' | '\u{2212}', Some(&(at, next))) = (starts, c, chars.peek()) else {
            continue;
        };
        let amount = next.is_ascii_digit() || (bidi_class(next) == BidiClass::ET && next != '%');
        if let (true, Some(&level)) = (amount, levels.get(at))
            && let Some(sign) = levels.get_mut(i..at)
        {
            sign.fill(level);
        }
    }
}

/// Whether `c` stays with the character it follows: a mark, a joiner or another invisible one.
pub fn follows(c: char) -> bool {
    matches!(bidi_class(c), BidiClass::NSM | BidiClass::BN)
}

/// Run `run` of `line` in pieces from left to right, for a shaper that is not told the direction
/// and takes it from a piece's letters: a word is one piece (its letters join); in a run from right
/// to left every other character is its own, to be drawn as [`mirrored`] says; in a run from left
/// to right the digits of Arabic scripts are, which such a shaper would reverse.
pub fn pieces(line: &str, run: &Run) -> Vec<Range<usize>> {
    #[derive(PartialEq)]
    enum Kind {
        Word,
        Alone,
    }
    let mut out: Vec<(Kind, Range<usize>)> = Vec::new();
    for (i, c) in line.get(run.range.clone()).unwrap_or("").char_indices() {
        let start = run.range.start + i;
        let end = start + c.len_utf8();
        let kind = if right_to_left(c) == run.right_to_left && (c.is_alphabetic() || !run.right_to_left) {
            Kind::Word
        } else {
            Kind::Alone
        };
        match out.last_mut() {
            Some((last, r)) if follows(c) || (kind == Kind::Word && *last == Kind::Word) => r.end = end,
            _ => out.push((kind, start..end)),
        }
    }
    if run.right_to_left {
        out.reverse();
    }
    out.into_iter().map(|(_, r)| r).collect()
}

/// The character drawn for `c` in a run from right to left: the other bracket of a pair, else `c`.
pub fn mirrored(c: char) -> char {
    const PAIRS: [(char, char); 16] = [
        ('(', ')'),
        ('[', ']'),
        ('{', '}'),
        ('<', '>'),
        ('«', '»'),
        ('‹', '›'),
        ('≤', '≥'),
        ('≪', '≫'),
        ('⟨', '⟩'),
        ('⟪', '⟫'),
        ('〈', '〉'),
        ('《', '》'),
        ('「', '」'),
        ('『', '』'),
        ('【', '】'),
        ('〔', '〕'),
    ];
    PAIRS
        .iter()
        .find_map(|&(a, b)| match c {
            _ if c == a => Some(b),
            _ if c == b => Some(a),
            _ => None,
        })
        .unwrap_or(c)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use serde_json::{Value, json};

    use super::*;
    use crate::fallback::{Ask, Fallback, FoundFace, stand_in_each};
    use crate::fonts::LoadedFace;
    use crate::{Font, FontBook, RenderOptions};

    /// Hebrew and Arabic letters, and digits written with Arabic text, each drawn as the bundled
    /// Selawik draws the second: a line is then read off its glyphs.
    const LETTERS: [(char, char); 13] = [
        ('א', 'a'),
        ('ב', 'b'),
        ('ג', 'c'),
        ('ד', 'd'),
        ('ه', 'h'),
        ('م', 'm'),
        ('ر', 'r'),
        ('س', 's'),
        ('٢', '2'),
        ('٦', '6'),
        ('۱', '1'),
        ('۳', '3'),
        ('\u{5b8}', '\''),
    ];

    /// The bundled faces, and one with [`LETTERS`] for what they lack.
    fn book() -> FontBook {
        let face = Arc::new(FoundFace {
            name: "letters".into(),
            data: Arc::new(stand_in_each("Letters", &LETTERS).unwrap()),
            index: 0,
        });
        let chars: Vec<char> = LETTERS.iter().map(|l| l.0).collect();
        let faces = Fallback::new();
        faces.provide(&Ask::new(chars.clone(), Vec::new()), vec![(face, chars)]);
        FontBook::bundled_only().with_fallback(faces)
    }

    fn font() -> Font {
        Font::new("Segoe UI", 20.0)
    }

    /// The glyphs drawn for `text`, from left to right, as Latin text.
    fn drawn(book: &FontBook, text: &str) -> String {
        let selawik = LoadedFace::new(Arc::new(crate::SELAWIK_REGULAR.to_vec()), 0).unwrap();
        let (mut glyphs, _) = book.layout_vector(&font(), text);
        glyphs.sort_by(|a, b| a.x.total_cmp(&b.x));
        glyphs
            .iter()
            .map(|g| {
                // both faces have Selawik's glyphs
                let mut ascii = (' '..='~').chain(['…']);
                ascii
                    .find(|c| selawik.glyph(*c).is_some_and(|x| x.0 == g.gid))
                    .unwrap_or('?')
            })
            .collect()
    }

    #[test]
    fn a_line_is_drawn_in_its_visual_order() {
        let b = book();
        for (text, want) in [
            // the three rows of docs/gaps.md G254
            ("אב גד", "dc ba"),
            ("مر هس م", "m sh rm"),
            ("אב 2026", "2026 ba"),
            ("مر 2026", "2026 rm"),
            ("Sales אב 2026", "Sales 2026 ba"),
            // brackets are turned, Latin words and numbers keep their order
            ("אב 2026 (EUR)", "(EUR) 2026 ba"),
            ("אב (גד) Net 12.5%", "Net 12.5% (dc) ba"),
            ("Net [אב גד] 12", "Net [dc ba] 12"),
            ("אב <גד", "dc> ba"),
            // digits of Arabic scripts are read from left to right
            ("مر ٢٦", "26 rm"),
            ("مر ۱۳", "13 rm"),
            // a number's sign stays at its left, a dash is punctuation
            ("-12.5 אב", "ba -12.5"),
            ("مر -3", "-3 rm"),
            ("אב (+7)", "(+7) ba"),
            ("אב-12", "12-ba"),
            ("אב 10-12", "10-12 ba"),
            // nothing to reorder
            ("Net (12) x", "Net (12) x"),
        ] {
            assert_eq!(drawn(&b, text), want, "{text}");
        }
        assert!(b.missing_glyphs().is_empty());
        // a vowel sign stays with its letter
        assert_eq!(drawn(&b, "אב\u{5b8}ג").replace('\'', ""), "cba");
    }

    /// An amount whose currency sign is no letter is read from the right in a visual that is; one
    /// number, and a text with letters, are drawn as anywhere.
    #[test]
    fn an_amount_takes_the_direction_of_its_visual() {
        let b = book();
        for (text, alone, turned) in [
            ("-1,234.50 $", "-1,234.50 $", "$ -1,234.50"),
            ("10 - 20", "10 - 20", "20 - 10"),
            ("-12.5%", "-12.5%", "-12.5%"),
            ("12 K", "12 K", "12 K"),
            ("12 אב", "ba 12", "ba 12"),
        ] {
            assert_eq!(drawn(&b, text), alone);
            assert_eq!(drawn(&b, &in_turned(text)), turned);
        }
        assert!((b.measure(&font(), &in_turned("12 $")) - b.measure(&font(), "12 $")).abs() < 0.01);
    }

    /// A glyph that is not its letter's own says which letters it stands for, which a PDF needs: here a
    /// letter and its vowel sign; the others say nothing.
    #[test]
    fn a_glyph_knows_its_letters() {
        let of = |text: &str| -> Vec<(Option<String>, bool)> {
            let (glyphs, _) = book().layout_vector(&font(), text);
            let said = glyphs
                .iter()
                .map(|g| (g.text.as_ref().map(|t| t.letters.to_string()), g.within));
            said.collect()
        };
        assert!(of("אב (12)").iter().all(|g| *g == (None, false)));
        let marked = of("אב\u{5b8}");
        assert_eq!(marked.len(), 3);
        assert!(marked.contains(&(Some("\u{5b8}ב".into()), false)) && marked.contains(&(None, true)));
    }

    #[test]
    fn the_order_takes_no_more_room() {
        let b = book();
        let w = |t: &str| b.measure(&font(), t);
        assert!((w("Net אב 12") - w("Net ") - w("אב") - w(" 12")).abs() < 0.01);
    }

    #[test]
    fn text_is_cut_as_it_is_read() {
        let b = book();
        let text = "אב גד 2026 אב גד";
        let cut = b.fit(&font(), text, b.measure(&font(), "אב גד 20…") + 0.5);
        assert_eq!(cut, "אב גד 20…");
        assert_eq!(drawn(&b, &cut), "…20 dc ba");
        // a line cut from a paragraph keeps its direction
        let p = paragraph(text);
        assert_eq!(p, Some(true));
        let line = |p, t: &str| drawn(&b, &line_of(p, t.to_string()));
        assert_eq!(line(p, "Net אב."), ".ba Net");
        assert_eq!(line(p, "Net 12."), ".Net 12");
        assert_eq!(line(paragraph("Net אב גד"), "גד 12."), "12 dc.");
        assert_eq!(line(paragraph("Net 12."), "Net 12."), "Net 12.");
    }

    #[test]
    fn the_lines_of_a_label_keep_its_direction() {
        let b = book();
        let snap = text_box(json!([]), 100.0);
        let ctx = crate::data::Ctx::new(&snap, &b, None);
        let label = "אב גד Net אב.";
        let order = |lines: Vec<String>| lines.iter().map(|l| drawn(&b, l)).collect::<Vec<_>>();
        let room = b.measure(&font(), "Net אב.") + 1.0;
        let lines = crate::keyinf::wrap(&ctx, &font(), label, room);
        assert_eq!(order(lines), ["dc ba", ".ba Net"]);
        // under a column of a chart
        let room = crate::charts::tw(&ctx, "Net אב.", 20.0) + 1.0;
        let lines = crate::axes::words_wrap(&ctx, label, room, 20.0).unwrap();
        assert_eq!(order(lines), ["dc ba", ".ba Net"]);
    }

    fn text_box(runs: Value, width: f32) -> Value {
        json!({"version": 1, "model": {"culture": "he-IL", "tables": []},
               "report": {"theme": null, "pages": [{"name": "p", "display_name": "P", "width": 600, "height": 400,
                 "visuals": [{"name": "t", "type": "textbox", "x": 10, "y": 10, "width": width, "height": 300,
                              "text": {"paragraphs": [{"runs": runs}]}}]}]}})
    }

    /// The texts of a text box: line by line, each from left to right.
    fn lines(snap: &Value) -> Vec<String> {
        let b = book();
        let o = RenderOptions {
            system_fonts: false,
            text_dump: true,
            ..RenderOptions::default()
        };
        let none = HashMap::<String, Vec<u8>>::new();
        let mut texts = crate::render_page(snap, 0, &none, &b, &o).unwrap().texts;
        texts.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        let mut out: Vec<(f32, String)> = Vec::new();
        for t in texts {
            let words = drawn(&b, &t.text);
            match out.last_mut() {
                Some((y, l)) if (*y - t.y).abs() < 1.0 => l.push_str(&words),
                _ => out.push((t.y, words)),
            }
        }
        out.into_iter().map(|l| l.1).collect()
    }

    /// In a box read from right to left, by the first letter; in one read from left to right, from the
    /// left, as Power BI Desktop.
    #[test]
    fn a_text_box_orders_its_words_across_styles_and_lines() {
        let both = |runs: Value, width: f32| {
            let mut snap = text_box(runs, width);
            let ltr = lines(&snap);
            snap["report"]["pages"][0]["visuals"][0]["rtl"] = json!(true);
            (lines(&snap), ltr)
        };
        let of = |all: &[&str]| all.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let one = json!([{"text": "אב גד 2026", "font_size": 15}]);
        assert_eq!(both(one, 400.0), (of(&["2026 dc ba"]), of(&["2026 dc ba"])));
        let styles = json!([{"text": "אב (ג", "font_size": 15},
                            {"text": "ד) Net", "font_size": 15, "underline": true}]);
        assert_eq!(both(styles, 400.0), (of(&["Net (dc) ba"]), of(&["(dc) ba Net"])));
        // the second line starts with a Latin word, in a paragraph read from right to left
        let long = json!([{"text": "אבאבאבאב Net גד", "font_size": 15}]);
        let b = book();
        let room = b.measure(&Font::new("Segoe UI", 20.0), "אבאבאבאב ") + 8.0;
        let (rtl, ltr) = both(long, room);
        assert_eq!(
            (rtl, ltr),
            (of(&["babababa", "dc Net"]), of(&["babababa", "Net dc"]))
        );
    }

    /// Direction characters without end, and every kind of character beside them, never panic.
    #[test]
    fn hostile_lines_are_drawn() {
        let b = book();
        let kinds: Vec<char> = "\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}\
                                \u{200e}\u{200f}\u{61c}\u{2028}\u{2029}\u{85}\n\t אم٢۱\u{5b8}\u{301}\u{200d}([)>a1+,\u{1f600}\u{1e900}"
            .chars()
            .collect();
        let mut seed = 7usize;
        for len in [1, 2, 3, 8, 40, 200] {
            for _ in 0..60 {
                let text: String = (0..len)
                    .filter_map(|_| {
                        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) & 0x7fff_ffff;
                        kinds.get((seed >> 8) % kinds.len())
                    })
                    .collect();
                assert!(b.measure(&font(), &text).is_finite());
                // each byte is in one run, and in one piece of it
                for p in [None, Some(false), Some(true)] {
                    let mut bytes: Vec<usize> = Vec::new();
                    for run in visual_runs(&text, p) {
                        bytes.extend(pieces(&text, &run).into_iter().flatten());
                    }
                    bytes.sort_unstable();
                    assert!(bytes.into_iter().eq(0..text.len()), "{text:?}");
                }
            }
        }
        assert!(b.measure(&font(), &"\u{2067}(א".repeat(20_000)).is_finite());
    }
}
