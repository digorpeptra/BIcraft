//! Where a word of a chart goes so that nothing crosses it: the lines and the words drawn before it,
//! the places it may take one after the other, and names written on two lines. The same in our
//! renderer and in the visuals' TypeScript (`crates/engine/src/visual_runtime/clear.ts`), held equal
//! by the engine's golden tests.
//! Role: render visual

use crate::look::width_units;
use crate::room;

/// Most stretches of line and most points looked at for one drawing.
const MOST: usize = 60_000;

/// What a word has to keep clear of.
#[derive(Default)]
pub(crate) struct Clear {
    /// The stretches of line, each with the line it is of.
    lines: Vec<(usize, [f64; 4])>,
    /// The words and the marks, `[x0, y0, x1, y1]`.
    boxes: Vec<[f64; 4]>,
}

impl Clear {
    /// Line `of` runs through `points`.
    pub(crate) fn line(&mut self, of: usize, points: &[(f64, f64)]) {
        for w in points.windows(2) {
            if self.lines.len() >= MOST {
                return;
            }
            if let [a, b] = w {
                self.lines.push((of, [a.0, a.1, b.0, b.1]));
            }
        }
    }

    pub(crate) fn mark(&mut self, b: [f64; 4]) {
        if self.boxes.len() < MOST {
            self.boxes.push(b);
        }
    }

    /// Whether no word or mark lies under `b`.
    pub(crate) fn open(&self, b: &[f64; 4]) -> bool {
        !self
            .boxes
            .iter()
            .any(|q| q[0] < b[2] && b[0] < q[2] && q[1] < b[3] && b[1] < q[3])
    }

    /// Whether no line but line `but` crosses `b`.
    pub(crate) fn uncrossed(&self, b: &[f64; 4], but: Option<usize>) -> bool {
        !self.lines.iter().any(|(of, s)| Some(*of) != but && crosses(s, b))
    }

    /// Whether nothing lies under `b`.
    pub(crate) fn free(&self, b: &[f64; 4]) -> bool {
        self.open(b) && self.uncrossed(b, None)
    }
}

/// Whether the stretch from (`s[0]`, `s[1]`) to (`s[2]`, `s[3]`) goes through box `b`.
fn crosses(s: &[f64; 4], b: &[f64; 4]) -> bool {
    if s[0].max(s[2]) < b[0] || s[0].min(s[2]) > b[2] || s[1].max(s[3]) < b[1] || s[1].min(s[3]) > b[3] {
        return false;
    }
    // the box's corners are not all on one side of the stretch
    let side = |x: f64, y: f64| (s[2] - s[0]) * (y - s[1]) - (s[3] - s[1]) * (x - s[0]);
    let at = [
        side(b[0], b[1]),
        side(b[2], b[1]),
        side(b[0], b[3]),
        side(b[2], b[3]),
    ];
    !(at.iter().all(|v| *v > 0.0) || at.iter().all(|v| *v < 0.0))
}

/// `s` on at most `most` lines of `width` pixels, broken between its words (between any two letters of
/// a language that writes no space); what is past the last line is cut with an ellipsis. Empty when
/// too little of it is left to name anything.
pub(crate) fn wrapped(s: &str, size: f64, width: f64, most: usize) -> Vec<String> {
    let one = size * 0.55;
    let fits = |s: &str| width_units(s) as f64 * one <= width + 0.01;
    if fits(s) || most < 2 {
        let l = room::name(s, size, width);
        return if l.is_empty() { Vec::new() } else { vec![l] };
    }
    let spaced = s.contains(' ');
    let words: Vec<String> = if spaced {
        s.split(' ')
            .filter(|w| !w.is_empty())
            .map(str::to_string)
            .collect()
    } else if width_units(s) > s.chars().count() {
        s.chars().map(String::from).collect()
    } else {
        vec![s.to_string()]
    };
    let gap = if spaced { " " } else { "" };
    let mut out: Vec<String> = Vec::new();
    let mut line = String::new();
    let mut i = 0;
    while let Some(w) = words.get(i) {
        let next = if line.is_empty() {
            w.clone()
        } else {
            format!("{line}{gap}{w}")
        };
        if line.is_empty() || fits(&next) {
            line = next;
            i += 1;
            continue;
        }
        if out.len() + 1 == most {
            break;
        }
        out.push(std::mem::take(&mut line));
    }
    // the last line has the rest, cut
    if let Some(rest) = words.get(i..).filter(|r| !r.is_empty()) {
        line = format!("{line}{gap}{}", rest.join(gap));
    }
    out.push(line);
    let out: Vec<String> = out.iter().map(|l| room::name(l, size, width)).collect();
    if out.iter().any(String::is_empty) {
        // a word that has no room cut: the whole on one line
        let l = room::name(s, size, width);
        return if l.is_empty() { Vec::new() } else { vec![l] };
    }
    out
}

/// The widest of `lines`, as every width here is estimated.
pub(crate) fn wide(lines: &[String], size: f64) -> f64 {
    lines
        .iter()
        .map(|l| width_units(l) as f64 * size * 0.55)
        .fold(0.0, f64::max)
}

/// The width `s` really takes in the sans serif fonts a visual is drawn with, near enough for the
/// ground behind it: the other widths, made to be safe, leave a gap at its end.
fn drawn_wide(s: &str, size: f64) -> f64 {
    let of = |c: char| match c {
        'i' | 'j' | 'l' | 'I' | '|' | '!' | '.' | ',' | ':' | ';' | '\'' | ' ' => 0.28,
        'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '/' | '-' => 0.38,
        'm' | 'w' | 'M' | 'W' | '%' | '@' | '…' => 0.9,
        'A'..='Z' => 0.7,
        'a'..='z' | '0'..='9' => 0.53,
        _ => width_units(c.encode_utf8(&mut [0; 4])) as f64 * 0.58,
    };
    s.chars().map(of).sum::<f64>() * size
}

/// The widest of `lines` as [`drawn_wide`] measures them.
pub(crate) fn snug(lines: &[String], size: f64) -> f64 {
    lines.iter().map(|l| drawn_wide(l, size)).fold(0.0, f64::max)
}

/// [`wrapped`], but a name that the safe widths would cut is whole when it really has the room.
pub(crate) fn whole_or_cut(s: &str, size: f64, width: f64, most: usize) -> Vec<String> {
    let cut = |l: &[String]| l.iter().any(|x| x.ends_with('…'));
    let safe = wrapped(s, size, width, most);
    if safe.is_empty() || cut(&safe) {
        let near = wrapped(s, size, width * 1.25, most);
        if !near.is_empty() && !cut(&near) && snug(&near, size) <= width {
            return near;
        }
    }
    safe
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_whole_on_two_lines_before_it_is_cut() {
        assert_eq!(wrapped("Product page", 10.0, 50.0, 2), ["Product", "page"]);
        assert_eq!(wrapped("Product page", 10.0, 80.0, 2), ["Product page"]);
        assert_eq!(
            wrapped("One two three four", 10.0, 45.0, 2),
            ["One two", "three f…"]
        );
        // no space to break at, and too narrow for anything
        assert_eq!(wrapped("Unbreakable", 10.0, 40.0, 2), ["Unbrea…"]);
        assert!(wrapped("Product page", 10.0, 12.0, 2).is_empty());
        assert_eq!(
            wrapped("東京都港区芝公園", 10.0, 50.0, 2).concat(),
            "東京都港区芝公園"
        );
    }

    #[test]
    fn a_box_beside_a_slanted_line_is_clear_of_it() {
        let mut c = Clear::default();
        c.line(0, &[(0.0, 0.0), (100.0, 100.0)]);
        assert!(!c.free(&[40.0, 45.0, 60.0, 55.0]));
        assert!(
            c.free(&[60.0, 10.0, 80.0, 20.0]),
            "within the line's bounds, off the line"
        );
        assert!(c.uncrossed(&[40.0, 45.0, 60.0, 55.0], Some(0)));
    }
}
