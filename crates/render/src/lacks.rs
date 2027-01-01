//! What is said of a visual whose answer lacks something for want of time, rows or memory
//! (`data.cut_short`, docs/dev/render.md "What was cut short"): its order, its totals, items, points…
//! A line under the visual, a warning sign and words, the reasons in its tooltip and in the visual's note.
//!
//! Role: format visual warning

use serde_json::Value;

use crate::canvas::Canvas;
use crate::charts::Bx;
use crate::data::{Ctx, arr, clip, get, sk};

/// Each thing a visual may lack (`what`), the key of its words in the page's language, and these in English.
const LACKS: [(&str, &str, &str); 9] = [
    ("order", "lacks_order", "Not sorted as asked"),
    ("totals", "lacks_totals", "Totals not computed"),
    ("shares", "lacks_shares", "Values, not percentages"),
    ("items", "lacks_items", "Items missing"),
    ("sparklines", "lacks_sparklines", "Sparklines incomplete"),
    ("calculations", "lacks_calculations", "Calculations incomplete"),
    ("highlight", "lacks_highlight", "Highlighting incomplete"),
    (
        "formatting",
        "lacks_formatting",
        "Conditional formatting not applied",
    ),
    ("text", "lacks_text", "Text cut short"),
];

/// Says under visual `v` what it lacks: returns the box left to the visual, and what its note says, in
/// English with the reasons.
pub(crate) fn line(cv: &mut Canvas, ctx: &Ctx<'_>, b: Bx, v: &Value) -> (Bx, Option<String>) {
    let data = get(v, "data");
    // a visual in error as a whole draws no value
    if get(data, "error").is_object() {
        return (b, None);
    }
    // (key influencers have an estimate in the place of data)
    // (a text box has no data: it says itself what it lacks)
    let list = [data, get(get(v, "key_influencers"), "estimate"), v].into_iter();
    let list: Vec<&Value> = list.flat_map(|d| arr(get(d, "cut_short"))).collect();
    let mut tip: Vec<(String, String)> = Vec::new();
    let mut note: Vec<String> = Vec::new();
    for l in list.iter().take(LACKS.len()) {
        let Some((_, key, words)) = LACKS.iter().find(|(what, _, _)| *what == sk(l, "what")) else {
            continue;
        };
        let why = clip(sk(l, "why"), 400);
        note.push(format!("{}: {why}", words.to_lowercase()));
        tip.push((ctx.t(key, words), why));
    }
    if tip.is_empty() {
        return (b, None);
    }
    let words: Vec<&str> = tip.iter().map(|(w, _)| w.as_str()).collect();
    let left = crate::past::warned(cv, ctx, b, &words.join(" · "), &tip);
    (left, Some(note.join("; ")))
}
