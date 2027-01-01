//! Where a line may be cut in a text whose letters need no space between them: between two letters of
//! Chinese, Japanese or Korean, but never so that a line starts with a closing mark or ends with an
//! opening one (the rules browsers follow, UAX #14, in short). A word of another script stays whole.
//!
//! Role: format text locale

use std::ops::Range;

/// Marks no line starts with: closing ones, full stops and commas, the small letters and the signs that
/// belong to what they follow.
const CLOSING: &str = ")]}｝）］〕〉》」』】〙〗〟’”»｠、。，．・：；！？!?,.:;‼⁇⁈⁉…‥ー々〻ヽヾゝゞ〜～‐–%％℃‰\
ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿ";
/// Marks no line ends with: opening ones, and the signs written before an amount.
const OPENING: &str = "([{｛（［〔〈《「『【〘〖〝‘“«｟$€£¥￥＄￡";

/// Whether `c` is a letter or a mark of a script written without spaces, or of Korean, whose words are
/// cut between their syllables too.
fn unspaced(c: char) -> bool {
    matches!(u32::from(c),
        0x2E80..=0x312F | 0x3190..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF
        | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// Whether a line may end with `a` and the next start with `b`, neither of them a space.
pub(crate) fn between(a: char, b: char) -> bool {
    (unspaced(a) || unspaced(b))
        && !OPENING.contains(a)
        && !CLOSING.contains(b)
        && !crate::bidi::follows(b)
        && !crate::bidi::follows(a)
}

/// The parts of `word` no line is cut in, in order.
pub(crate) fn parts(word: &str) -> Vec<&str> {
    let mut ends: Vec<usize> = Vec::new();
    let mut last: Option<char> = None;
    for (i, c) in word.char_indices() {
        if last.is_some_and(|a| between(a, c)) {
            ends.push(i);
        }
        last = Some(c);
    }
    ends.push(word.len());
    let mut from = 0;
    let part = |to: usize| {
        let r: Range<usize> = from..to;
        from = to;
        word.get(r)
    };
    ends.into_iter()
        .filter_map(part)
        .filter(|p| !p.is_empty())
        .collect()
}

/// The parts of `text` a line may be cut between, each with the space before it: a word, or a part of one
/// ([`parts`]).
pub(crate) fn words(text: &str) -> impl Iterator<Item = (&'static str, &str)> {
    text.split_whitespace().flat_map(|word| {
        let parts = parts(word).into_iter().enumerate();
        parts.map(|(i, p)| (if i == 0 { " " } else { "" }, p))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// However wide a text box is, none of its lines starts with a closing mark nor ends with an opening one,
    /// and no letter is lost.
    #[test]
    fn a_text_box_cuts_its_lines_where_it_may() {
        let text = "売上は前年より増加しました。「東京」と「大阪」（関西）が、全体の半分です！";
        let none = std::collections::HashMap::<String, Vec<u8>>::new();
        let options = crate::RenderOptions {
            system_fonts: false,
            text_dump: true,
            ..crate::RenderOptions::default()
        };
        let mut several = 0;
        for width in (90..400).step_by(7) {
            let snap = serde_json::json!({"version": 1, "model": {"culture": "ja-JP"},
                "report": {"pages": [{"name": "p", "display_name": "P", "width": 500, "height": 900, "visuals": [
                    {"name": "t", "type": "textbox", "x": 0, "y": 0, "width": width, "height": 900,
                     "text": {"paragraphs": [{"runs": [{"text": text, "font_size": 15}]}]}}]}]}});
            let book = crate::FontBook::bundled_only();
            let lines = crate::render_page(&snap, 0, &none, &book, &options)
                .unwrap()
                .texts;
            several += usize::from(lines.len() > 1);
            assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<String>(), text);
            for l in &lines {
                let (first, last) = (l.text.chars().next().unwrap(), l.text.chars().last().unwrap());
                assert!(
                    !CLOSING.contains(first) && !OPENING.contains(last),
                    "{width}: {}",
                    l.text
                );
            }
        }
        assert!(several > 10, "{several}");
    }

    #[test]
    fn marks_stay_with_the_words_they_close_or_open() {
        for (text, want) in [
            (
                "売上（前年）は、増加。",
                vec!["売", "上", "（前", "年）", "は、", "増", "加。"],
            ),
            ("「合計」です", vec!["「合", "計」", "で", "す"]),
            ("データ", vec!["デー", "タ"]),
            ("2026年Power BI", vec!["2026", "年", "Power BI"]),
            ("매출액", vec!["매", "출", "액"]),
            ("Sales (net)", vec!["Sales (net)"]),
            ("", vec![]),
        ] {
            assert_eq!(parts(text), want, "{text}");
        }
        let spaced: Vec<_> = words("売上 net sales").collect();
        assert_eq!(spaced, [(" ", "売"), ("", "上"), (" ", "net"), (" ", "sales")]);
    }
}
