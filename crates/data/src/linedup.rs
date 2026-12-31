//! Text files whose columns are lined up with spaces, with no separator: where every line has some, a
//! column ends (`docs/formats/data-sources.md`, *Shapes of real files*).
//!
//! Role: infer column (locale)

/// Fewest lines that tell columns from words that happen to be under each other, and fewest that do it
/// with one space only between two columns.
const LINES: usize = 5;
/// Fewest lines when the first one names the columns, each of the others fills them all, and one holds numbers.
const LINES_NAMED: usize = 2;
const LINES_FOR_ONE: usize = 20;
/// Longest line and most columns looked at.
const MAX_WIDTH: usize = 4_096;
const MAX_COLUMNS: usize = 256;

/// The columns found in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinedUp {
    /// Where each column starts, in characters.
    pub starts: Vec<usize>,
    /// The texts of the first line, when they are names: some column has a number in every other line.
    pub names: Option<Vec<String>>,
    /// The second line only underlines the names: it is no row.
    pub ruled: bool,
    /// The first line whose value goes over a cut, its number and how many there are: what the start of a file
    /// does not show.
    pub crossed: Option<(String, usize, usize)>,
}

/// What the lines hold between two positions.
#[derive(Default)]
struct Field {
    /// Lines with something there; with something at its first place, at its last.
    filled: usize,
    first: usize,
    last: usize,
    letters: bool,
}

/// The part of `line` from `from` up to `to`.
fn part(line: &[char], from: usize, to: usize) -> &[char] {
    let to = to.min(line.len());
    line.get(from.min(to)..to).unwrap_or_default()
}

fn trimmed(line: &[char], from: usize, to: usize) -> String {
    part(line, from, to).iter().collect::<String>().trim().to_string()
}

impl Field {
    fn of(lines: &[Vec<char>], from: usize, to: usize) -> Self {
        let mut out = Self::default();
        for l in lines {
            let p = part(l, from, to);
            if p.iter().all(|c| c.is_whitespace()) {
                continue;
            }
            let at = |i: usize| p.get(i).is_some_and(|c| !c.is_whitespace());
            out.filled += 1;
            out.first += usize::from(at(0));
            out.last += usize::from(at((to - from).saturating_sub(1)));
            out.letters |= p.iter().any(|c| c.is_alphabetic());
        }
        out
    }

    fn most(&self, n: usize) -> bool {
        n.saturating_mul(10) >= self.filled.saturating_mul(9)
    }
}

/// The columns the second line draws under the names of the first one (`-----  ---`), as the listings of
/// database tools do: no line may have a character just before one of them.
fn ruled(text: &str, lines: &[Vec<char>]) -> Option<LinedUp> {
    let rule: Vec<char> = text.lines().nth(1)?.trim_end().chars().collect();
    let drawn = |c: &char| matches!(c, '-' | '=');
    if lines.get(1) != Some(&rule) || !rule.iter().all(|c| drawn(c) || *c == ' ') {
        return None;
    }
    let from = |i: usize| i.checked_sub(1).is_none_or(|b| rule.get(b) == Some(&' '));
    let mut starts: Vec<usize> = (0..rule.len())
        .filter(|i| rule.get(*i).is_some_and(drawn) && from(*i))
        .collect();
    let free = |l: &Vec<char>, at: usize| {
        let before = at.checked_sub(1).and_then(|b| l.get(b));
        before.is_none_or(|c| c.is_whitespace())
    };
    if !(2..=MAX_COLUMNS).contains(&starts.len()) || !lines.iter().all(|l| starts.iter().all(|s| free(l, *s)))
    {
        return None;
    }
    if let Some(first) = starts.first_mut() {
        *first = 0;
    }
    let head = lines.first()?;
    let ends = starts.iter().skip(1).copied().chain([usize::MAX]);
    let names: Vec<String> = starts
        .iter()
        .zip(ends)
        .map(|(a, b)| trimmed(head, *a, b))
        .collect();
    let told = names.iter().all(|n| !n.is_empty());
    told.then_some(LinedUp {
        starts,
        names: Some(names),
        ruled: true,
        crossed: None,
    })
}

/// The columns of `text`, whose last line may be cut (`whole`: it is not); `None` when it has a tab, a
/// line that is too long, or no two columns.
pub(crate) fn find(text: &str, whole: bool) -> Option<LinedUp> {
    let text = if whole {
        text
    } else {
        text.rsplit_once('\n').map_or("", |(lines, _)| lines)
    };
    // positions count UTF-16 units in M: a character of two would shift them
    if text.contains('\t') || text.chars().any(|c| u32::from(c) > 0xffff) {
        return None;
    }
    let lines: Vec<Vec<char>> = text
        .lines()
        .map(|l| l.trim_end().chars().collect::<Vec<char>>())
        .filter(|l| !l.is_empty())
        .collect();
    let width = lines.iter().map(Vec::len).max()?;
    if width > MAX_WIDTH {
        return None;
    }
    if let Some(found) = ruled(text, &lines) {
        return Some(found);
    }
    if lines.len() < LINES_NAMED {
        return None;
    }
    let mut used = vec![false; width];
    for l in &lines {
        for (u, c) in used.iter_mut().zip(l) {
            *u |= !c.is_whitespace();
        }
    }
    let least = if lines.len() < LINES_FOR_ONE { 2 } else { 1 };
    // the runs of places something is in, those too close to each other as one
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for (i, _) in used.iter().enumerate().filter(|(_, u)| **u) {
        match runs.last_mut() {
            Some((_, end)) if i - *end < least => *end = i + 1,
            _ => runs.push((i, i + 1)),
        }
    }
    // words lined up neither at their start nor at their end go on from the column before them
    let mut columns: Vec<(usize, usize, bool)> = Vec::new();
    for (from, to) in runs {
        let f = Field::of(&lines, from, to);
        let left = f.most(f.first);
        match columns.last_mut() {
            Some((_, end, _)) if f.letters && !left && !f.most(f.last) => *end = to,
            _ => columns.push((from, to, left)),
        }
    }
    if !(2..=MAX_COLUMNS).contains(&columns.len()) {
        return None;
    }
    let mut starts = vec![0];
    for w in columns.windows(2) {
        if let [(_, end, _), (from, _, left)] = w {
            // a number longer than those seen grows to the left, a word to the right
            starts.push(if *left { *from } else { (*end + 1).min(*from) });
        }
    }
    let names = names(&lines, &starts, width);
    let ends = || starts.iter().skip(1).copied().chain([width]);
    let full = |l: &Vec<char>| {
        starts
            .iter()
            .zip(ends())
            .all(|(a, b)| !trimmed(l, *a, b).is_empty())
    };
    if lines.len() < LINES && (names.is_none() || !lines.iter().all(full)) {
        return None;
    }
    Some(LinedUp {
        starts,
        names,
        ruled: false,
        crossed: None,
    })
}

/// The columns of `text` cut where its reader says that they start, whether anything is between them or not.
pub(crate) fn at(text: &str, starts: &[usize]) -> LinedUp {
    let lines: Vec<Vec<char>> = text
        .lines()
        .take(LOOKED)
        .map(|l| l.trim_end().chars().collect::<Vec<char>>())
        .filter(|l| !l.is_empty())
        .collect();
    let width = lines.iter().map(Vec::len).max().unwrap_or(0);
    // the last line may be cut
    let whole = lines.split_last().map_or(&[][..], |(_, l)| l);
    let whole = if whole.len() < 2 { &lines } else { whole };
    LinedUp {
        starts: starts.to_vec(),
        names: names(whole, starts, width),
        ruled: false,
        crossed: None,
    }
}

/// Lines looked at for the names of columns whose places are given.
const LOOKED: usize = 1_000;

/// Whether a value of `line` goes over the start of a column.
pub(crate) fn crosses(line: &str, starts: &[usize]) -> bool {
    let mut last = ' ';
    let mut next = starts.iter().skip(1).peekable();
    for (i, c) in line.chars().enumerate() {
        if next.next_if_eq(&&i).is_some() && !last.is_whitespace() && !c.is_whitespace() {
            return true;
        }
        last = c;
    }
    false
}

fn names(lines: &[Vec<char>], starts: &[usize], width: usize) -> Option<Vec<String>> {
    let (first, rest) = lines.split_first()?;
    let ends = starts.iter().skip(1).copied().chain([width]);
    let columns: Vec<(usize, usize)> = starts.iter().copied().zip(ends).collect();
    let number = |t: &str| crate::value::parse_double(t, '.').is_some();
    let names: Vec<String> = columns.iter().map(|(a, b)| trimmed(first, *a, *b)).collect();
    let told = names.iter().all(|n| !n.is_empty() && !number(n))
        && columns
            .iter()
            .any(|(a, b)| rest.iter().all(|l| number(&trimmed(l, *a, *b))));
    told.then_some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn starts(lines: &[&str]) -> Option<Vec<usize>> {
        find(&lines.join("\n"), true).map(|l| l.starts)
    }

    #[test]
    fn words_of_a_name_are_not_columns() {
        let lines = [
            "A1  NORTH PIER    12.5",
            "A2  OLD    MILL    3.0",
            "A3  LONG VALLEY  112.5",
            "A4  BAY            7.0",
            "A5  EAST   GATE   12.5",
        ];
        // the last column may hold longer numbers than these
        assert_eq!(starts(&lines), Some(vec![0, 4, 16]));
        // too few lines to tell
        assert_eq!(starts(&lines[..4]), None);
        // but with names over them, and a number in each line
        let few = ["CODE  PLACE  DEPTH", "A1    NORTH   12.5", "A2    BAY      3.0"];
        assert_eq!(starts(&few), Some(vec![0, 6, 12]));
        assert_eq!(starts(&["It rained  all day", "and in the  2 bays"]), None);
        // sentences have no column
        let text = [
            "It rained all day",
            "and the wind was",
            "strong at the pier",
            "so we went home",
            "early",
        ];
        assert_eq!(starts(&text), None);
    }
}
