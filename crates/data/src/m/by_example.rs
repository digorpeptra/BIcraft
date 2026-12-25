//! Column from examples (the Power Query editor's Add column › Column from examples): the M
//! formulas that may give the value typed for one row, from the row's values.
//!
//! BIcraft's own search over a small, stated set of expressions ([`FAMILIES`]), written from the
//! public Power Query M function reference (Microsoft Learn): a text as it is or in another case,
//! part of a text (a delimiter, a count of characters, its digits), texts, numbers and date parts
//! joined with fixed text, a part or a format of a date, a rounding, a format or a range of a
//! number, a number changed by a constant, two numbers combined. It evaluates nothing and
//! promises nothing: the caller evaluates every candidate over the examples with BIcraft's M
//! evaluator, keeps those that give them all, and says so when none does.
//!
//! Role: infer m-expression column

use std::collections::HashSet;

use super::transform::{field, text};
use super::transform_more::{ColumnOp, OpArgs};

/// What the search tries, in words (the answer says it when nothing fits).
pub const FAMILIES: &[&str] = &[
    "a text as it is, in another case, trimmed, or its length",
    "part of a text: before, after or between delimiters, its first, last or middle characters, its digits",
    "texts, numbers and date parts joined with fixed text",
    "part of a date or time, or a date in a usual format",
    "a number rounded, formatted, padded with zeros, or its range (20-29)",
    "a number changed by one constant (two examples or more)",
    "two numbers added, subtracted, multiplied or divided",
];

/// Most candidates one search gives.
pub const MAX_CANDIDATES: usize = 500;
/// Longest example and longest text searched, in characters.
pub const MAX_TEXT: usize = 500;
/// Most columns searched.
pub const MAX_COLUMNS: usize = 50;
/// Most joins tried before the search stops looking for more.
const MAX_JOINS: usize = 300;
/// Most places a join's search visits.
const MAX_VISITS: usize = 20_000;
/// Most column pieces in one join.
const MAX_PIECES: usize = 4;
/// Most places an example is looked up at in one text.
const MAX_PLACES: usize = 8;
/// Most number columns combined two by two.
const MAX_PAIRED: usize = 20;

/// The value of a column in the example's row.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Text(String),
    Number(f64),
    Date {
        year: i64,
        month: i64,
        day: i64,
        /// The column holds a date and time.
        time: bool,
    },
    Time,
}

/// A formula that may give the example.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// The M of one row, as Custom column takes it (`Text.Start([City], 3)`).
    pub formula: String,
    /// The new column's default name.
    pub name: &'static str,
    /// The lower, the simpler: the order candidates are preferred in.
    pub cost: u32,
}

#[derive(Default)]
struct Found {
    list: Vec<Candidate>,
    seen: HashSet<String>,
}

impl Found {
    fn push(&mut self, cost: u32, name: &'static str, formula: String) {
        if self.seen.insert(formula.clone()) {
            self.list.push(Candidate { formula, name, cost });
        }
    }

    /// A column operation of the editor's menus over `x`.
    fn op(&mut self, cost: u32, op: &str, args: &OpArgs, x: &str) {
        if let Ok(o) = ColumnOp::from_name(op, args) {
            self.push(cost, o.column_name(), o.apply(x));
        }
    }
}

/// The formulas that may give `example` from `row` (column names and values), the simplest
/// first; `examples`: how many the caller has (a constant is only looked for with two or more).
pub fn candidates(row: &[(String, Cell)], example: &str, examples: usize) -> Vec<Candidate> {
    let mut out = Found::default();
    let want: Vec<char> = example.chars().collect();
    if want.is_empty() || want.len() > MAX_TEXT {
        return out.list;
    }
    let number = as_number(example);
    let row: Vec<&(String, Cell)> = row.iter().take(MAX_COLUMNS).collect();
    for (column, cell) in &row {
        let x = field(column);
        match cell {
            Cell::Text(s) => of_text(&mut out, &x, s, &want),
            Cell::Number(n) => of_number(&mut out, &x, *n, example, number, examples),
            Cell::Date { time, .. } => of_date(&mut out, &x, *time),
            Cell::Time => {
                for op in ["hour", "minute", "second", "start_of_hour"] {
                    out.op(2, op, &OpArgs::default(), &x);
                }
            }
        }
    }
    if let Some(n) = number {
        pairs(&mut out, &row, n);
    }
    joins(&mut out, &row, &want);
    out.list.sort_by_key(|c| c.cost);
    out.list.truncate(MAX_CANDIDATES);
    out.list
}

/// A number typed as an example: a decimal comma reads as a point.
pub fn as_number(t: &str) -> Option<f64> {
    let t = t.trim();
    let starts = t.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+' || c == '.');
    if !starts {
        return None;
    }
    t.replacen(',', ".", 1)
        .parse::<f64>()
        .ok()
        .filter(|x| x.is_finite())
}

/// The number `t` is when it is written plainly: `0007` and `1.50` are texts that show a number
/// in a format, which the number alone does not give.
pub fn plain_number(t: &str) -> Option<f64> {
    let digits = t.trim().trim_start_matches('-');
    let padded = digits.starts_with('0') && digits.chars().nth(1).is_some_and(|c| c.is_ascii_digit());
    let zeros = digits.contains(['.', ',']) && digits.ends_with('0');
    as_number(t).filter(|_| !padded && !zeros)
}

fn same_letter(a: char, b: char) -> bool {
    a == b || a.to_lowercase().eq(b.to_lowercase())
}

fn proper(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut inside = false;
    for c in s.chars() {
        if inside {
            out.extend(c.to_lowercase());
        } else {
            out.extend(c.to_uppercase());
        }
        inside = c.is_alphabetic();
    }
    out
}

/// The case functions that turn `s` into `want`: none when they are the same.
fn cases(s: &str, want: &str) -> Vec<Option<&'static str>> {
    if s == want {
        return vec![None];
    }
    let mut out = Vec::new();
    if s.to_uppercase() == want {
        out.push(Some("Text.Upper"));
    }
    if s.to_lowercase() == want {
        out.push(Some("Text.Lower"));
    }
    if proper(s) == want {
        out.push(Some("Text.Proper"));
    }
    out
}

fn wrap(case: Option<&str>, x: String) -> String {
    match case {
        Some(f) => format!("{f}({x})"),
        None => x,
    }
}

/// Where `d` starts in `s`, one after the other without overlap.
fn places(s: &[char], d: &[char]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while !d.is_empty() && s.get(i..).is_some_and(|r| r.len() >= d.len()) {
        if s.get(i..).is_some_and(|r| r.starts_with(d)) {
            out.push(i);
            i = i.saturating_add(d.len());
        } else {
            i = i.saturating_add(1);
        }
    }
    out
}

/// The run of characters around a part that are neither letters nor digits, and its character
/// next to the part.
fn delimiters(run: Vec<char>, next: Option<char>) -> Vec<Vec<char>> {
    let mut out = Vec::new();
    if let Some(c) = next.filter(|_| run.len() > 1) {
        out.push(vec![c]);
    }
    if !run.is_empty() {
        out.insert(0, run);
    }
    out
}

fn string(c: &[char]) -> String {
    c.iter().collect()
}

fn of_text(out: &mut Found, x: &str, s: &str, want: &[char]) {
    let chars: Vec<char> = s.chars().collect();
    if chars.is_empty() || chars.len() > MAX_TEXT {
        return;
    }
    let none = OpArgs::default();
    out.push(0, "Copy", x.to_string());
    for op in ["trim", "upper", "lower", "proper", "clean"] {
        out.op(1, op, &none, x);
    }
    for case in ["Text.Upper", "Text.Lower", "Text.Proper"] {
        out.push(2, "Trim", format!("{case}(Text.Trim({x}))"));
    }
    out.op(3, "length", &none, x);
    let digits: Vec<char> = chars.iter().copied().filter(char::is_ascii_digit).collect();
    if digits == want {
        out.push(7, "Digits", format!("Text.Select({x}, {{\"0\"..\"9\"}})"));
    }
    if want.len() >= chars.len() {
        return;
    }
    let example = string(want);
    let last = chars.len().saturating_sub(want.len());
    let starts = (0..=last).filter(|p| {
        chars
            .get(*p..)
            .is_some_and(|r| r.iter().zip(want).all(|(a, b)| same_letter(*a, *b)))
    });
    for p in starts.take(MAX_PLACES) {
        let q = p.saturating_add(want.len());
        let (Some(before), Some(part), Some(after)) = (chars.get(..p), chars.get(p..q), chars.get(q..))
        else {
            continue;
        };
        for case in cases(&string(part), &example) {
            let extra = if case.is_some() { 2 } else { 0 };
            part_of_text(out, x, &chars, (before, after), want.len(), case, extra);
        }
    }
}

/// The formulas that cut the part between `before` and `after` (`n` characters) out of `chars`.
fn part_of_text(
    out: &mut Found,
    x: &str,
    chars: &[char],
    (before, after): (&[char], &[char]),
    n: usize,
    case: Option<&str>,
    extra: u32,
) {
    let edge = |c: &&char| !c.is_alphanumeric();
    let right = delimiters(
        after.iter().take_while(edge).copied().collect(),
        after.first().copied(),
    );
    let mut run: Vec<char> = before.iter().rev().take_while(edge).copied().collect();
    run.reverse();
    let left = delimiters(run, before.last().copied());
    let end = before.len().saturating_add(n);
    if before.is_empty() {
        for (i, d) in right.iter().enumerate() {
            let at = places(chars, d);
            let Some(k) = at.iter().position(|p| *p == end) else {
                continue;
            };
            let cost = 4 + extra + u32::from(i > 0) + if k > 0 { 2 } else { 0 };
            let d = text(&string(d));
            let f = if k == 0 {
                format!("Text.BeforeDelimiter({x}, {d})")
            } else {
                format!("Text.BeforeDelimiter({x}, {d}, {k})")
            };
            out.push(cost, "Text Before Delimiter", wrap(case, f));
            if k > 0 && k.saturating_add(1) == at.len() {
                let f = format!("Text.BeforeDelimiter({x}, {d}, {{0, RelativePosition.FromEnd}})");
                out.push(cost, "Text Before Delimiter", wrap(case, f));
            }
        }
        out.push(
            8 + extra,
            "First Characters",
            wrap(case, format!("Text.Start({x}, {n})")),
        );
    }
    if after.is_empty() {
        for (i, d) in left.iter().enumerate() {
            let at = places(chars, d);
            let start = before.len().saturating_sub(d.len());
            let Some(k) = at.iter().position(|p| *p == start) else {
                continue;
            };
            let cost = 4 + extra + u32::from(i > 0) + if k > 0 { 2 } else { 0 };
            let d = text(&string(d));
            if k > 0 && k.saturating_add(1) == at.len() {
                let f = format!("Text.AfterDelimiter({x}, {d}, {{0, RelativePosition.FromEnd}})");
                out.push(cost, "Text After Delimiter", wrap(case, f));
            }
            let f = if k == 0 {
                format!("Text.AfterDelimiter({x}, {d})")
            } else {
                format!("Text.AfterDelimiter({x}, {d}, {k})")
            };
            out.push(cost, "Text After Delimiter", wrap(case, f));
        }
        out.push(
            8 + extra,
            "Last Characters",
            wrap(case, format!("Text.End({x}, {n})")),
        );
    }
    if !before.is_empty() && !after.is_empty() {
        for (i, a) in left.iter().enumerate() {
            for (j, b) in right.iter().enumerate() {
                let start = before.len().saturating_sub(a.len());
                let Some(k) = places(chars, a).iter().position(|p| *p == start) else {
                    continue;
                };
                let cost = 5 + extra + u32::from(i > 0) + u32::from(j > 0) + if k > 0 { 2 } else { 0 };
                let (a, b) = (text(&string(a)), text(&string(b)));
                let f = if k == 0 {
                    format!("Text.BetweenDelimiters({x}, {a}, {b})")
                } else {
                    format!("Text.BetweenDelimiters({x}, {a}, {b}, {k})")
                };
                out.push(cost, "Text Between Delimiters", wrap(case, f));
            }
        }
        let f = format!("Text.Middle({x}, {}, {n})", before.len());
        out.push(14 + extra, "Text Range", wrap(case, f));
    }
}

/// The date formats tried, beside the parts of the Date menu.
const DATE_FORMATS: [&str; 17] = [
    "yyyy-MM-dd",
    "dd/MM/yyyy",
    "MM/dd/yyyy",
    "dd.MM.yyyy",
    "dd-MM-yyyy",
    "yyyyMMdd",
    "yyyy-MM",
    "yyyy/MM",
    "yyyyMM",
    "MM/yyyy",
    "MM-yyyy",
    "MMM yyyy",
    "MMMM yyyy",
    "d MMMM yyyy",
    "MMM",
    "ddd",
    "yy",
];

fn of_date(out: &mut Found, x: &str, time: bool) {
    let none = OpArgs::default();
    out.push(0, "Copy", x.to_string());
    for op in [
        "year",
        "month",
        "day",
        "quarter",
        "month_name",
        "day_name",
        "start_of_month",
        "end_of_month",
        "start_of_year",
        "end_of_year",
        "start_of_quarter",
        "end_of_quarter",
        "day_of_year",
        "week_of_year",
        "start_of_week",
        "end_of_week",
        "days_in_month",
        "week_of_month",
        "day_of_week",
    ] {
        out.op(2, op, &none, x);
    }
    if time {
        for op in ["date_only", "time_only", "hour", "minute", "second"] {
            out.op(3, op, &none, x);
        }
    }
    let f = if time { "DateTime.ToText" } else { "Date.ToText" };
    for format in DATE_FORMATS {
        out.push(4, "Date Text", format!("{f}({x}, {})", text(format)));
    }
}

/// `n` as M writes it, 12 significant digits (a constant read off two rounded numbers).
fn constant(n: f64) -> Option<String> {
    let n: f64 = format!("{n:.11e}").parse().ok()?;
    let shown = n.abs() < 1e12 && (n == 0.0 || n.abs() > 1e-9);
    shown.then(|| super::transform::Literal::Number(n).m())
}

fn of_number(out: &mut Found, x: &str, n: f64, example: &str, want: Option<f64>, examples: usize) {
    let none = OpArgs::default();
    out.push(0, "Copy", x.to_string());
    if matches!(example, "true" | "false") {
        out.op(2, "is_even", &none, x);
        out.op(2, "is_odd", &none, x);
    }
    for format in ["0", "0.0", "0.00", "#,##0", "#,##0.00", "0%", "0.0%", "0.00%"] {
        out.push(7, "Number Text", format!("Number.ToText({x}, {})", text(format)));
    }
    range(out, x, n, example);
    let Some(want) = want else { return };
    if example.starts_with('0') && example.bytes().all(|b| b.is_ascii_digit()) {
        out.push(
            6,
            "Padded Number",
            format!("Text.PadStart(Text.From({x}), {}, \"0\")", example.len()),
        );
    }
    let decimals = example.split(['.', ',']).nth(1).map_or(0, str::len);
    let round = OpArgs {
        count: u64::try_from(decimals).ok(),
        ..OpArgs::default()
    };
    out.op(3, "round", &round, x);
    for op in ["round_up", "round_down", "abs", "sign"] {
        out.op(3, op, &none, x);
    }
    if examples < 2 {
        return;
    }
    let sum = want - n;
    if let Some(k) = constant(sum.abs()) {
        let (op, name) = if sum < 0.0 {
            ('-', "Subtraction")
        } else {
            ('+', "Addition")
        };
        out.push(9, name, format!("{x} {op} {k}"));
    }
    if n != 0.0
        && let Some(k) = constant(want / n)
    {
        out.push(9, "Multiplication", format!("{x} * {k}"));
    }
    if want != 0.0
        && let Some(k) = constant(n / want).filter(|k| k != "0")
    {
        out.push(10, "Division", format!("{x} / {k}"));
    }
}

/// `20-29`, `20 - 30`, `21 to 30`: the range of whole numbers `n` falls in.
fn range(out: &mut Found, x: &str, n: f64, example: &str) {
    let digits = |t: &str| t.bytes().take_while(u8::is_ascii_digit).count();
    let sign = usize::from(example.starts_with('-'));
    let split = sign.saturating_add(digits(example.get(sign..).unwrap_or_default()));
    let (Some(lo), Some(rest)) = (example.get(..split), example.get(split..)) else {
        return;
    };
    let Some(d) = rest.find(|c: char| c.is_ascii_digit()) else {
        return;
    };
    let (Some(sep), Some(hi)) = (rest.get(..d), rest.get(d..)) else {
        return;
    };
    // `1.50`, `31/12` or `10:30` is a number, a date or a time, not a range
    let one_value = matches!(sep.trim(), "." | "," | "/" | ":");
    if sep.is_empty() || one_value || sep.chars().count() > 8 {
        return;
    }
    let (Ok(lo), Ok(hi)) = (lo.parse::<i32>(), hi.parse::<i32>()) else {
        return;
    };
    let (lo, hi) = (i64::from(lo), i64::from(hi));
    if hi <= lo || n < lo as f64 || n > hi as f64 {
        return;
    }
    let sep = text(sep);
    // round steps first: 0-9 is a ten, not a nine
    let cost = |step: i64| if step % 5 == 0 { 5 } else { 8 };
    let wide = hi - lo;
    let whole = wide + 1;
    let low = |step: i64| format!("Number.RoundDown({x} / {step}) * {step}");
    if lo % whole == 0 {
        out.push(
            cost(whole),
            "Range",
            format!("Text.From({0}) & {sep} & Text.From({0} + {wide})", low(whole)),
        );
    }
    if lo % wide == 0 {
        out.push(
            cost(wide),
            "Range",
            format!("Text.From({0}) & {sep} & Text.From({0} + {wide})", low(wide)),
        );
    }
    if (lo - 1) % whole == 0 {
        let high = format!("Number.RoundUp({x} / {whole}) * {whole}");
        out.push(
            cost(whole),
            "Range",
            format!("Text.From({high} - {wide}) & {sep} & Text.From({high})"),
        );
    }
}

/// Whether two numbers are one value up to what a double loses.
pub fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1e-3)
}

fn pairs(out: &mut Found, row: &[&(String, Cell)], want: f64) {
    let numbers: Vec<(String, f64)> = row
        .iter()
        .filter_map(|(c, v)| match v {
            Cell::Number(n) => Some((field(c), *n)),
            _ => None,
        })
        .take(MAX_PAIRED)
        .collect();
    for (i, (a, x)) in numbers.iter().enumerate() {
        for (j, (b, y)) in numbers.iter().enumerate() {
            if i < j && close(x + y, want) {
                out.push(4, "Addition", format!("{a} + {b}"));
            }
            if i < j && close(x * y, want) {
                out.push(4, "Multiplication", format!("{a} * {b}"));
            }
            if i != j && close(x - y, want) {
                out.push(4, "Subtraction", format!("{a} - {b}"));
            }
            if i != j && *y != 0.0 && close(x / y, want) {
                out.push(5, "Division", format!("{a} / {b}"));
            }
        }
    }
}

/// A piece of a join: its M, its text in the example's row and its cost.
struct Piece {
    m: String,
    text: Vec<char>,
    cost: u32,
}

/// The pieces column `x` gives a join whatever the example.
fn pieces(x: &str, cell: &Cell) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    let mut add = |cost: u32, m: String, t: &str| {
        let text: Vec<char> = t.chars().collect();
        if !text.is_empty() && !out.iter().any(|p| p.text == text) {
            out.push(Piece { m, text, cost });
        }
    };
    match cell {
        Cell::Text(s) => {
            let trimmed = s.trim();
            add(1, x.to_string(), s);
            add(2, format!("Text.Upper({x})"), &s.to_uppercase());
            add(2, format!("Text.Lower({x})"), &s.to_lowercase());
            add(2, format!("Text.Proper({x})"), &proper(s));
            add(3, format!("Text.Trim({x})"), trimmed);
            if let Some((first, rest)) = s.split_once(' ') {
                add(4, format!("Text.BeforeDelimiter({x}, \" \")"), first);
                add(4, format!("Text.AfterDelimiter({x}, \" \")"), rest);
            }
        }
        Cell::Number(n) => {
            if n.fract() == 0.0 && n.abs() < 1e15 {
                add(1, format!("Text.From({x})"), &format!("{n:.0}"));
            } else {
                add(1, format!("Text.From({x})"), &n.to_string());
            }
        }
        Cell::Date { year, month, day, .. } => {
            let quarter = (month + 2) / 3;
            add(2, format!("Text.From(Date.Year({x}))"), &year.to_string());
            add(
                3,
                format!("Text.From(Date.QuarterOfYear({x}))"),
                &quarter.to_string(),
            );
            add(3, format!("Text.From(Date.Month({x}))"), &month.to_string());
            add(3, format!("Text.From(Date.Day({x}))"), &day.to_string());
            add(3, format!("Date.ToText({x}, \"MM\")"), &format!("{month:02}"));
            add(3, format!("Date.ToText({x}, \"dd\")"), &format!("{day:02}"));
        }
        Cell::Time => {}
    }
    out
}

/// The joins' search: where it is in the example and what it holds so far.
struct Joins<'a> {
    want: &'a [char],
    /// Each column's M, its text (a text column's) and its pieces.
    columns: Vec<(String, Vec<char>, Vec<Piece>)>,
    visits: usize,
    found: Vec<(u32, String)>,
}

fn joins(out: &mut Found, row: &[&(String, Cell)], want: &[char]) {
    let columns = row
        .iter()
        .map(|(c, cell)| {
            let x = field(c);
            let whole = match cell {
                Cell::Text(s) => s.chars().take(MAX_TEXT).collect(),
                _ => Vec::new(),
            };
            let pieces = pieces(&x, cell);
            (x, whole, pieces)
        })
        .collect();
    let mut search = Joins {
        want,
        columns,
        visits: 0,
        found: Vec::new(),
    };
    search.at(0, &mut Vec::new(), &mut Vec::new(), (0, None), 5);
    for (cost, m) in search.found {
        out.push(cost, "Merged", m);
    }
}

/// Shortest piece that may touch fixed text of its own kind (a letter by a letter, a digit by a
/// digit): a shorter one there splits a word or a number by chance (`"zebr" & [Initial]`).
const WORD: usize = 3;

/// Whether a piece of `n` characters whose edge is `a` may stand next to fixed character `b`.
fn may_touch(n: usize, a: char, b: char) -> bool {
    n >= WORD || !((a.is_alphabetic() && b.is_alphabetic()) || (a.is_numeric() && b.is_numeric()))
}

impl Joins<'_> {
    /// Tries what may stand at place `at`: a piece of a column, else a fixed character
    /// (`fixed`: those just before; `used`: how many pieces so far, and the length and last
    /// character of the piece just before). One level per piece and per fixed character: at most
    /// [`MAX_TEXT`] deep.
    fn at(
        &mut self,
        at: usize,
        parts: &mut Vec<String>,
        fixed: &mut Vec<char>,
        (used, before): (usize, Option<(usize, char)>),
        cost: u32,
    ) {
        self.visits = self.visits.saturating_add(1);
        if self.visits > MAX_VISITS || self.found.len() >= MAX_JOINS {
            return;
        }
        let Some(rest) = self.want.get(at..).filter(|r| !r.is_empty()) else {
            let mut parts = parts.clone();
            if !fixed.is_empty() {
                parts.push(text(&string(fixed)));
            }
            if used > 0 && parts.len() > 1 {
                self.found.push((cost, parts.join(" & ")));
            }
            return;
        };
        if used < MAX_PIECES {
            let mut next: Vec<(usize, u32, String)> = Vec::new();
            for (x, whole, pieces) in &self.columns {
                for p in pieces {
                    if rest.starts_with(&p.text) {
                        next.push((p.text.len(), p.cost, p.m.clone()));
                    }
                }
                // its first characters, as many as the example has here
                let same = |f: fn(char, char) -> bool| {
                    whole.iter().zip(rest).take_while(|(a, b)| f(**a, **b)).count()
                };
                let n = same(|a, b| a == b);
                if n > 0 && n < whole.len() {
                    next.push((n, 6, format!("Text.Start({x}, {n})")));
                }
                let any = same(same_letter);
                if any > n && any < whole.len() {
                    let (a, b) = (
                        string(whole.get(..any).unwrap_or_default()),
                        string(rest.get(..any).unwrap_or_default()),
                    );
                    for case in cases(&a, &b).into_iter().flatten() {
                        next.push((any, 7, format!("{case}(Text.Start({x}, {any}))")));
                    }
                }
            }
            // the longest pieces first
            next.sort_by_key(|(n, cost, _)| (std::cmp::Reverse(*n), *cost));
            let first = rest.first().copied().unwrap_or_default();
            for (n, c, m) in next {
                if fixed.last().is_some_and(|b| !may_touch(n, first, *b)) {
                    continue;
                }
                let end = n.checked_sub(1).and_then(|i| rest.get(i)).copied();
                let held = parts.len();
                if !fixed.is_empty() {
                    parts.push(text(&string(fixed)));
                }
                parts.push(m);
                self.at(
                    at.saturating_add(n),
                    parts,
                    &mut Vec::new(),
                    (used.saturating_add(1), end.map(|e| (n, e))),
                    cost.saturating_add(c),
                );
                parts.truncate(held);
            }
        }
        let split = |c: &char| before.is_some_and(|(n, end)| fixed.is_empty() && !may_touch(n, end, *c));
        if let Some(c) = rest.first().filter(|c| !split(c)) {
            fixed.push(*c);
            // dearer than a column's initial (6): that one says where the letter comes from
            let more = if c.is_alphanumeric() { 7 } else { 1 };
            self.at(
                at.saturating_add(1),
                parts,
                fixed,
                (used, before),
                cost.saturating_add(more),
            );
            fixed.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_cell(c: &str, v: &str) -> (String, Cell) {
        (c.into(), Cell::Text(v.into()))
    }

    /// The search ends on inputs made to blow it up, within its caps.
    #[test]
    fn the_search_is_bounded_on_repetitive_text() {
        let row: Vec<(String, Cell)> = (0..80)
            .map(|i| text_cell(&format!("C{i}"), &"a".repeat(499)))
            .collect();
        for example in [
            "a".repeat(498),
            "ab".repeat(249),
            "é a".repeat(100),
            "-".repeat(500),
        ] {
            assert!(candidates(&row, &example, 2).len() <= MAX_CANDIDATES);
        }
        assert!(candidates(&row, &"a".repeat(MAX_TEXT + 1), 1).is_empty());
        for n in [f64::MIN, f64::MAX, f64::NAN, f64::INFINITY, 0.0, -0.0] {
            let row = [
                ("N".to_string(), Cell::Number(n)),
                ("M".to_string(), Cell::Number(n)),
            ];
            for example in ["0", "-2147483648-2147483647", "1e308", "-", "0-0", "9-10", "٣-٤"] {
                candidates(&row, example, 2);
            }
        }
    }

    /// A constant is only looked for when a second example can tell it from another.
    #[test]
    fn one_example_gives_no_constant() {
        let row = [("N".to_string(), Cell::Number(10.0))];
        let has = |n| candidates(&row, "12", n).iter().any(|c| c.formula == "[N] + 2");
        assert!(!has(1) && has(2));
    }
}
