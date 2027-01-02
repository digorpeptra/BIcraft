//! Numbers and dates as the text files of a country write them: which type a column of texts is,
//! and what a reader of the file should be told because the same texts read otherwise elsewhere
//! (`docs/formats/data-sources.md`, *Text files of other countries*).
//!
//! Role: infer number date (locale)

use std::borrow::Cow;

use bicraft_model::DataType;
use bicraft_vertipaq::CellValue;

use crate::value::{self, Culture, DateOrder};

/// A number a file writes with groups, a currency symbol, a per cent sign or brackets, as the plain
/// number parsers read it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Written {
    /// Digits and the culture's decimal separator, `e-2` after a percentage.
    pub plain: String,
    pub percent: bool,
}

fn blank(c: char) -> bool {
    matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '\u{2009}')
}

/// `t` without the minus sign in front of it, and whether it had one.
fn unsigned(t: &str) -> (&str, bool) {
    match t.strip_prefix(['-', '\u{2212}']) {
        Some(r) => (r.trim_start_matches(blank), true),
        None => (t, false),
    }
}

/// The digits of a whole part without its group separators: groups of three (in India, of two before
/// the last three), one separator all along, no zero in front. `None`: not grouped so.
fn joined(whole: &str, c: &Culture) -> Option<String> {
    let sep = whole.chars().find(|x| c.groups.contains(*x))?;
    let mut parts: Vec<&str> = whole.split(sep).collect();
    let digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    let last = parts.pop().filter(|p| p.len() == 3 && digits(p))?;
    let (first, middle) = parts.split_first()?;
    if first.is_empty() || first.len() > 3 || first.starts_with('0') || !digits(first) {
        return None;
    }
    let of = |n: usize| middle.iter().all(|p| p.len() == n && digits(p));
    if !of(3) && !(c.indian_groups && first.len() < 3 && of(2)) {
        return None;
    }
    let mut out = first.to_string();
    middle.iter().for_each(|p| out.push_str(p));
    out.push_str(last);
    Some(out)
}

/// The number `text` is in culture `c`; `None` for a text that is not one, or whose groups are not
/// where the culture puts them (`1,5` in en-US, which .NET's parsers read as 15).
pub(crate) fn number(text: &str, c: &Culture) -> Option<Written> {
    let t = text.trim_matches(blank);
    let (t, bracketed) = match t.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
        Some(inner) => (inner.trim_matches(blank), true),
        None => (t, false),
    };
    let (t, before) = unsigned(t);
    let t = bicraft_locale::parse::strip_symbol(t, c.currency_symbol).unwrap_or(t);
    let (t, after) = unsigned(t);
    // `12-`, as accounting programs write it
    let (t, last) = match t.strip_suffix(['-', '\u{2212}']) {
        Some(r) => (r.trim_end_matches(blank), true),
        None => (t, false),
    };
    if u8::from(bracketed) + u8::from(before) + u8::from(after) + u8::from(last) > 1 {
        return None;
    }
    let (t, percent) = match t.strip_suffix('%') {
        Some(r) => (r.trim_end_matches(blank), true),
        None => (t, false),
    };
    let (whole, fraction) = match t.split_once(c.decimal_separator) {
        Some((w, f)) => (w, Some(f)),
        None => (t, None),
    };
    let digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    let whole = if digits(whole) {
        Cow::Borrowed(whole)
    } else {
        Cow::Owned(joined(whole, c)?)
    };
    if !fraction.is_none_or(digits) || (whole.is_empty() && fraction.is_none_or(str::is_empty)) {
        return None;
    }
    let mut plain = String::with_capacity(t.len() + 4);
    if bracketed || before || after || last {
        plain.push('-');
    }
    plain.push_str(&whole);
    if let Some(f) = fraction {
        plain.push(c.decimal_separator);
        plain.push_str(f);
    }
    if percent {
        plain.push_str("e-2");
    }
    Some(Written { plain, percent })
}

/// A number or a date written with the digits of Arabic (`١٦٣٤٫٣٢`), Persian or Urdu, with the digits
/// 0 to 9 and the culture's decimal separator; invisible direction marks, which spreadsheets write
/// into such dates, are left out. The digits and signs of full width (`１２．５`) too. Power Query reads neither (.NET's parsers take the digits 0 to 9
/// only), so only a file read by BIcraft goes through this. A text column keeps its texts.
fn western<'a>(text: &'a str, culture: &Culture) -> Cow<'a, str> {
    if text.is_ascii() {
        return Cow::Borrowed(text);
    }
    let digit = |c: char, zero: char| {
        let n = u32::from(c).checked_sub(u32::from(zero)).filter(|n| *n < 10)?;
        char::from_digit(n, 10)
    };
    let known = |c: char| {
        let arabic = digit(c, '\u{660}').or_else(|| digit(c, '\u{6f0}'));
        arabic.or_else(|| digit(c, '\u{ff10}'))
    };
    let mark = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{61c}');
    if !text.chars().any(|c| mark(c) || known(c).is_some()) {
        return Cow::Borrowed(text);
    }
    let one = |c: char| match c {
        '\u{66b}' => culture.decimal_separator,
        // `％` `，` `－` `．` `／` `：`, beside digits of full width
        '\u{ff05}' | '\u{ff0c}'..='\u{ff0f}' | '\u{ff1a}' => {
            char::from_u32(u32::from(c) - 0xfee0).unwrap_or(c)
        }
        _ => known(c).unwrap_or(c),
    };
    // `٬` groups thousands and nothing else, so it can go
    let kept = |c: &char| !mark(*c) && *c != '\u{66c}';
    Cow::Owned(text.chars().filter(kept).map(one).collect())
}

/// Whether `text` is a short date whose year has two digits, written in full (`05/01/26`, not `1.2.10`,
/// which may be a version).
fn short_year(text: &str) -> bool {
    let date = text.split(' ').next().unwrap_or("");
    let b = date.as_bytes();
    b.len() == 8 && matches!(b.get(2), Some(b'/' | b'-' | b'.')) && b.get(2) == b.get(5)
}

/// `text` as the plain parsers of [`value`] read it: a number without its groups, symbol, per cent
/// sign and brackets, a short date with a year of four digits; any other text as it is.
pub(crate) fn plain<'a>(text: &'a str, c: &Culture) -> Cow<'a, str> {
    let text = western(text, c);
    match forms(&text, c) {
        Some(read) => Cow::Owned(read),
        None => text,
    }
}

/// `text` as a value of type `to`, in any form a file has.
pub(crate) fn read(text: &str, to: DataType, culture: Culture) -> Result<CellValue, String> {
    value::parse_text_as_fast(text, to, culture)
        .or_else(|_| value::parse_text_as(&plain(text, &culture), to, culture))
}

fn forms(text: &str, c: &Culture) -> Option<String> {
    let t = text.trim();
    // most cells: digits, with a decimal separator at most
    if t.bytes().all(|b| b.is_ascii_digit()) || value::parse_double(t, c.decimal_separator).is_some() {
        return None;
    }
    if let Some(w) = number(t, c) {
        return Some(w.plain);
    }
    if let Some(longer) = value::with_century(t, c).filter(|_| short_year(t)) {
        return Some(longer);
    }
    if let Some(date) = value::signed_date(t) {
        return Some(date);
    }
    // `p. m.` after a time, whatever the culture
    value::half_day(t, "am", "pm").filter(|told| t.contains(':') && told != t)
}

/// The time of day alone that `text` is (`10:30`, `1:45 PM`, `1:45 p. m.`), as a part of a day.
pub(crate) fn clock(text: &str) -> Option<f64> {
    let t = western(text.trim(), &Culture::INVARIANT);
    let read = value::time_of_day(&t).or_else(|| value::time_of_day(&value::half_day(&t, "am", "pm")?));
    read.map(|ms| ms as f64 / 86_400_000.0)
}

/// Records looked at for a delimiter.
const DELIMITER_RECORDS: usize = 20;

/// Each of the first records of `text` that is not empty, as its characters outside double quotes with
/// the ones beside them.
fn outside_quotes(text: &str, mut each: impl FnMut(usize, char, char, char)) -> usize {
    let (mut record, mut quoted, mut before, mut empty) = (0, false, '\n', true);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && matches!(c, '\n' | '\r') {
            if !empty {
                record += 1;
            }
            if record == DELIMITER_RECORDS {
                return record;
            }
            empty = true;
            before = c;
            continue;
        } else if !quoted {
            each(record, before, c, chars.peek().copied().unwrap_or('\n'));
        }
        empty = false;
        before = c;
    }
    // the last record of a sample may be cut
    if empty || record == 0 {
        record + usize::from(!empty)
    } else {
        record
    }
}

/// Whether a delimiter other than the comma cuts the first records of `text` into as many fields
/// each while every comma is between two digits: they are decimal commas (`1,5;2,5`).
pub(crate) fn decimal_commas(text: &str) -> bool {
    let mut only_decimal = true;
    outside_quotes(text, |_, a, c, b| {
        if c == ',' && !(a.is_ascii_digit() && b.is_ascii_digit()) {
            only_decimal = false;
        }
    });
    only_decimal && ['\t', ';', '|'].iter().any(|d| regular(text, *d).is_some())
}

/// The fields of each of the first records of `text` cut at `d`, when they have as many, at least two.
fn regular(text: &str, d: char) -> Option<usize> {
    let mut counts = [1usize; DELIMITER_RECORDS + 1];
    let records = outside_quotes(text, |r, _, c, _| {
        if c == d
            && let Some(n) = counts.get_mut(r)
        {
            *n += 1;
        }
    });
    let first = *counts.first()?;
    let same = counts.iter().take(records.max(1)).all(|n| *n == first);
    (first > 1 && same).then_some(first)
}

/// The delimiter of a text file from its start: of comma, semicolon, tab and vertical bar, the one that
/// cuts the first records into the most fields, as many each; when none does so, the most frequent in
/// the first record (comma when none is there), or [`SPACES`].
pub(crate) fn delimiter(head: &str) -> char {
    if let Some(d) = told_delimiter(head) {
        return d;
    }
    let all = [',', ';', '\t', '|'];
    let commas = decimal_commas(head);
    let mut best = (',', 0);
    for d in all {
        if !(commas && d == ',')
            && let Some(n) = regular(head, d).filter(|n| *n > best.1)
        {
            best = (d, n);
        }
    }
    if best.1 > 0 {
        return best.0;
    }
    // lines of a title or notes above the table: the one most records are cut into as many fields by
    let table = |d: char| common(&widths(head, d)).map(|(width, seen)| (seen, width, d));
    if let Some((_, _, d)) = all
        .into_iter()
        .filter(|d| !(commas && *d == ','))
        .filter_map(table)
        .max_by_key(|(seen, width, _)| (*seen, *width))
    {
        return d;
    }
    if spaced(head) {
        return SPACES;
    }
    let mut counts = all.map(|d| (d, 0usize));
    outside_quotes(head, |r, _, c, _| {
        if r == 0
            && let Some(e) = counts.iter_mut().find(|(d, _)| *d == c)
        {
            e.1 += 1;
        }
    });
    let used = counts.iter().filter(|(_, n)| *n > 0);
    used.max_by_key(|(_, n)| *n).map_or(',', |(d, _)| *d)
}

/// Whether `d` cuts the first records of `text` into a table, rather than being the most frequent sign of
/// a file no delimiter cuts.
pub(crate) fn cuts(text: &str, d: char) -> bool {
    d == SPACES
        || told_delimiter(text) == Some(d)
        || regular(text, d).is_some()
        || common(&widths(text, d)).is_some()
}

/// `text` whose lines end with a carriage return alone, as old programs of the Mac write them, with line feeds:
/// what looks for the lines of a file knows these.
pub(crate) fn with_line_feeds(text: String) -> String {
    if !text.contains('\r') || text.contains("\r\n") {
        return text;
    }
    let mut quoted = false;
    let one = |c: char| {
        quoted ^= c == '"';
        if c == '\r' && !quoted { '\n' } else { c }
    };
    text.chars().map(one).collect()
}

/// Whether every comma of the first records of `text` is between two digits.
pub(crate) fn commas_in_numbers(text: &str) -> bool {
    let (mut some, mut all) = (false, true);
    outside_quotes(text, |_, a, c, b| {
        some |= c == ',';
        all &= c != ',' || (a.is_ascii_digit() && b.is_ascii_digit());
    });
    some && all
}

/// How a delimited text file starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Start {
    /// The lines before the table: a title, notes, `sep=;`.
    pub skip: usize,
    /// The fields of most of the first records, when the first one has fewer.
    pub columns: Option<usize>,
}

/// The delimiter a first line `sep=;` names, as spreadsheets write it.
pub(crate) fn told_delimiter(head: &str) -> Option<char> {
    let mut rest = head
        .lines()
        .next()?
        .trim_end_matches('\r')
        .strip_prefix("sep=")?
        .chars();
    let d = rest.next().filter(|d| !d.is_alphanumeric() && *d != '"')?;
    rest.next().is_none().then_some(d)
}

/// The delimiter of a file cut by white space, however long (`Csv.Document`'s empty delimiter).
pub(crate) const SPACES: char = '\0';

/// Whether white space cuts each of the first lines of `text` into as many fields, at least two. Not
/// when a line starts with some, which makes an empty field on that line only.
fn spaced(text: &str) -> bool {
    // the last line may be cut
    let whole = text.rsplit_once('\n').map_or("", |(lines, _)| lines);
    let mut lines = whole
        .lines()
        .filter(|l| !l.trim().is_empty())
        .take(DELIMITER_RECORDS);
    if text.starts_with([' ', '\t']) || text.contains("\n ") || text.contains("\n\t") {
        return false;
    }
    let count = |l: &str| l.split_whitespace().count();
    let first = lines.next().map_or(0, count);
    let mut others = 0usize;
    let same = lines.all(|l| {
        others += 1;
        count(l) == first
    });
    first > 1 && others > 0 && same && !text.contains('"')
}

/// The fields of each of the first records of `text` cut at `d`, empty lines included; a last record
/// that may be cut is left out when `text` has others.
fn widths(text: &str, d: char) -> Vec<usize> {
    let (mut out, mut width, mut quoted) = (Vec::new(), 1usize, false);
    let mut last = '\n';
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' if last == '\r' && !quoted => {}
            '\n' | '\r' if !quoted => {
                out.push(width);
                width = 1;
                if out.len() == START_RECORDS {
                    return out;
                }
            }
            c if c == d && !quoted => width += 1,
            _ => {}
        }
        last = c;
    }
    if out.is_empty() {
        out.push(width);
    }
    out
}

/// Records looked at for where a table starts: titles and notes take some.
const START_RECORDS: usize = 60;

/// The number of fields most of the first records have, more than one, when at least half have it.
fn common(widths: &[usize]) -> Option<(usize, usize)> {
    let many = widths.iter().filter(|w| **w > 1);
    let count = |n: usize| widths.iter().filter(|w| **w == n).count();
    let (seen, width) = many.map(|w| (count(*w), *w)).max()?;
    (seen > 1 && seen.saturating_mul(2) >= widths.len()).then_some((width, seen))
}

/// Where the table of `text`, cut at `d`, starts.
pub(crate) fn start(text: &str, d: char) -> Start {
    let told = usize::from(told_delimiter(text) == Some(d));
    let all = widths(text, d);
    let rest = all.get(told..).unwrap_or_default();
    let mut out = Start {
        skip: told,
        columns: None,
    };
    // (the line that names the delimiter would be taken for the first record, whose fields are counted)
    let named = rest.first().filter(|_| told > 0).copied();
    let (Some(first), Some((width, _))) = (rest.first(), common(rest)) else {
        out.columns = named;
        return out;
    };
    if *first >= width {
        out.columns = named;
        return out;
    }
    // a line of a title has few fields; a header may lack some (`a;b` over `1;2;`)
    if *first <= (width / 2).max(1) {
        out.skip += rest.iter().position(|w| *w == width).unwrap_or(0);
    }
    out.columns = Some(width);
    out
}

/// What a column of texts may still be, in pieces that merge.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Inference {
    alive: [bool; 4],
    any: bool,
    currency: bool,
    /// Some texts are percentages, some numbers are not.
    percent: bool,
    bare: bool,
    /// A text of three digits or more starts with a zero, and the length of the texts while they
    /// all have the same: codes of one width (`05914`, `71239`), which numbers would shorten. A
    /// month or a day written `07`, and `007` beside `8`, stay numbers.
    zero_led: bool,
    width: Option<usize>,
    widths_differ: bool,
}

impl Inference {
    const CANDIDATES: [DataType; 4] = [
        DataType::Int64,
        DataType::Double,
        DataType::DateTime,
        DataType::Boolean,
    ];

    pub fn new() -> Self {
        Self {
            alive: [true; 4],
            any: false,
            currency: false,
            percent: false,
            bare: false,
            zero_led: false,
            width: None,
            widths_differ: false,
        }
    }

    /// Adds one cell's text; `false` once no candidate is left (the column is text).
    pub fn add(&mut self, text: &str, culture: Culture) -> bool {
        let s = text.trim();
        if s.is_empty() {
            return true;
        }
        self.any = true;
        self.zero_led |= s.len() >= 3 && s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit());
        self.widths_differ |= *self.width.get_or_insert(s.len()) != s.len();
        if s.ends_with('%') {
            self.percent = true;
        } else {
            self.bare = true;
        }
        if culture.without_currency(s).is_some() {
            self.currency = true;
        }
        let parses = |t: DataType, s: &str| match t {
            DataType::Int64 => value::fast_int(s).is_some() || value::parse_int(s).is_some(),
            DataType::Double => value::parse_double(s, culture.decimal_separator).is_some(),
            DataType::DateTime => value::parse_datetime(s, culture).is_some(),
            _ => value::parse_bool(s).is_some(),
        };
        // written plainly, as most are; else in another form
        let plainly = self
            .alive
            .iter()
            .zip(Self::CANDIDATES)
            .any(|(ok, t)| *ok && parses(t, s));
        let read = if plainly {
            Cow::Borrowed(s)
        } else {
            plain(s, &culture)
        };
        for (ok, t) in self.alive.iter_mut().zip(Self::CANDIDATES) {
            if *ok && !parses(t, &read) {
                *ok = false;
            }
        }
        self.alive.contains(&true)
    }

    pub fn merge(&mut self, other: &Inference) {
        for (a, b) in self.alive.iter_mut().zip(other.alive) {
            *a &= b;
        }
        self.any |= other.any;
        self.currency |= other.currency;
        self.percent |= other.percent;
        self.bare |= other.bare;
        self.zero_led |= other.zero_led;
        self.widths_differ |=
            other.widths_differ || matches!((self.width, other.width), (Some(a), Some(b)) if a != b);
        self.width = self.width.or(other.width);
    }

    /// Whether every number is a percentage.
    pub fn is_percent(&self) -> bool {
        self.percent && !self.bare
    }

    /// First type in the order int64 → double → dateTime → boolean that every non-empty cell
    /// parses as; else string: also when every cell is empty, and when only some of the numbers
    /// are percentages (`5` beside `3 %` would be 5 and 0.03), or when the whole numbers are
    /// codes, which would lose the zeros they start with.
    pub fn result(&self) -> DataType {
        if !self.any || (self.percent && self.bare) {
            return DataType::String;
        }
        match self
            .alive
            .iter()
            .zip(Self::CANDIDATES)
            .find(|(ok, _)| **ok)
            .map_or(DataType::String, |(_, t)| t)
        {
            DataType::Int64 if self.zero_led && !self.widths_differ => DataType::String,
            DataType::Int64 | DataType::Double if self.currency => DataType::Decimal,
            t => t,
        }
    }
}

/// Why the values of a column read from a text file deserve a look.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoubtKind {
    /// Every date reads with the day and the month swapped too.
    DayMonth,
    /// Every separator of the numbers may be a decimal separator or one between thousands.
    Separator,
    /// A separator between thousands is not where thousands are: `1,5` read as 15.
    Groups,
    /// A text does not read as the column's type: its cell is blank.
    Unread,
    /// Characters lost, or likely from another code page.
    Characters,
    /// Digits read as a number, without the zeros in front: `01001` beside `2002`, read as 1001.
    Zeros,
    /// A column of lists or records, left out of the item so that it loads.
    Nested,
    /// Lines above the table, left out.
    Skipped,
    /// Marks for a missing value (`NA`, `-`, `..`) among numbers or dates, which make the column text.
    Marks,
    /// Every date has a year of the solar or lunar Hijri calendars (1250 to 1500), read as one of the Gregorian
    /// calendar.
    Calendar,
    /// Lines with nothing in them, each a row of blanks.
    Blank,
    /// Texts lined up with spaces, cut where every line has some.
    Cut,
    /// A value further in such a file that a cut goes through.
    Crossed,
}

impl DoubtKind {
    pub fn name(self) -> &'static str {
        match self {
            DoubtKind::DayMonth => "day_month",
            DoubtKind::Separator => "separator",
            DoubtKind::Groups => "groups",
            DoubtKind::Unread => "unread",
            DoubtKind::Characters => "characters",
            DoubtKind::Zeros => "zeros",
            DoubtKind::Nested => "nested",
            DoubtKind::Skipped => "skipped",
            DoubtKind::Marks => "marks",
            DoubtKind::Calendar => "calendar",
            DoubtKind::Blank => "blank",
            DoubtKind::Cut => "cut",
            DoubtKind::Crossed => "crossed",
        }
    }
}

/// One remark on a column of a text file.
#[derive(Debug, Clone, PartialEq)]
pub struct Doubt {
    pub column: String,
    pub kind: DoubtKind,
    /// The first text concerned, cut when long.
    pub text: String,
    /// The value stored for it; empty for a blank.
    pub read: String,
    /// The other value it may be; empty when none is known.
    pub other: String,
    /// The row of `text` (1-based) and how many texts are concerned.
    pub row: usize,
    pub count: usize,
    /// The other columns of which the same is to be said: a file's culture is asked for once.
    pub also: Vec<String>,
}

impl Doubt {
    /// The remark on a column of lists or records that an item leaves out.
    pub(crate) fn nested(column: &str) -> Self {
        Self {
            column: column.to_string(),
            ..Self::empty(DoubtKind::Nested)
        }
    }

    /// The remark on the `count` lines above a file's table, the first of which is `text`.
    pub(crate) fn skipped(text: &str, count: usize) -> Self {
        Self {
            text: value::truncate(text),
            row: 1,
            count,
            ..Self::empty(DoubtKind::Skipped)
        }
    }

    /// The remark on a file cut into `count` columns where all its lines have spaces.
    pub(crate) fn cut(line: &str, count: usize) -> Self {
        Self {
            text: value::truncate(line),
            row: 1,
            count,
            ..Self::empty(DoubtKind::Cut)
        }
    }

    /// The remark on the `count` lines whose value is cut in two, the first of which is the line `row`, `line`.
    pub(crate) fn crossed(line: &str, row: usize, count: usize) -> Self {
        Self {
            text: value::truncate(line),
            row,
            count,
            ..Self::empty(DoubtKind::Crossed)
        }
    }

    /// The remark on `count` rows of blanks, the first of which is `row`.
    pub(crate) fn blank(row: usize, count: usize) -> Self {
        Self {
            row,
            count,
            ..Self::empty(DoubtKind::Blank)
        }
    }

    fn empty(kind: DoubtKind) -> Self {
        Self {
            column: String::new(),
            kind,
            text: String::new(),
            read: String::new(),
            other: String::new(),
            row: 0,
            count: 0,
            also: Vec::new(),
        }
    }

    /// The columns it is about, as a sentence names them.
    pub fn columns(&self) -> String {
        const NAMED: usize = 5;
        let mut out = format!("`{}`", self.column);
        for name in self.also.iter().take(NAMED) {
            out.push_str(&format!(", `{name}`"));
        }
        if self.also.len() > NAMED {
            out.push_str(&format!(" and {} more", self.also.len() - NAMED));
        }
        out
    }

    /// The remark in English.
    pub fn message(&self) -> String {
        let columns = self.columns();
        let Doubt {
            column,
            text,
            read,
            other,
            row,
            count,
            ..
        } = self;
        match self.kind {
            DoubtKind::DayMonth => format!(
                "{columns}: `{text}` is read as {read}, and every date there also reads with the day and \
                 the month swapped ({other}): give the file's culture if it writes them so"
            ),
            DoubtKind::Separator => format!(
                "{columns}: `{text}` is read as {read}; in a file of another culture it is {other}: give the file's \
                 culture if it writes its numbers so"
            ),
            DoubtKind::Groups => format!(
                "`{column}`: `{text}` (row {row}) is read as {read}, its separator taken for one between thousands \
                 ({count} such values): give the file's culture"
            ),
            DoubtKind::Unread => format!(
                "`{column}`: `{text}` (row {row}) does not read as the column's type and is left blank ({count} such \
                 values): change the column's type or give the file's culture"
            ),
            DoubtKind::Characters => format!(
                "`{column}`: `{text}` (row {row}) seems written in another encoding: give the file's code page"
            ),
            DoubtKind::Zeros => format!(
                "`{column}`: `{text}` (row {row}) is read as {read}, without its zeros in front ({count} such values): \
                 if it is a code, make the column text"
            ),
            DoubtKind::Nested => format!(
                "`{column}` holds lists or records, which a column cannot: it is left out; expand it in the query \
                 to load its values"
            ),
            DoubtKind::Marks => format!(
                "`{column}`: `{text}` (row {row}) seems to stand for a missing value ({count} such texts) in a \
                 column of type {read}: it is kept as text; make these texts blank to read its values"
            ),
            DoubtKind::Cut => format!(
                "the lines are cut into {count} columns where all of them have spaces: check them, or give the \
                 file's delimiter"
            ),
            DoubtKind::Calendar => format!(
                "{columns}: `{text}` is read as {read}, in the Gregorian calendar, as every date there would be: if the \
                 years are those of a Hijri calendar, make the column text, or convert its dates where they come from"
            ),
            DoubtKind::Blank => format!(
                "{count} lines of the file are empty, from row {row}, and each is a row of blanks, which a count of \
                 rows takes in: remove blank rows in the query if they are not wanted"
            ),
            DoubtKind::Crossed => format!(
                "the lines are cut where the first ones have spaces, and {count} have a value there, which is cut \
                 in two, from line {row}: `{text}`; give the file's delimiter, or where its columns start"
            ),
            DoubtKind::Skipped => {
                format!("the first lines ({count}), above the table, are left out: `{text}`")
            }
        }
    }
}

/// What a value is, for a remark: a number with a point, an ISO date.
fn shown(v: &CellValue) -> String {
    match v {
        CellValue::Real(_) | CellValue::Int(_) | CellValue::Decimal(_) | CellValue::DateTime(_) => {
            value::format_invariant(v).unwrap_or_default()
        }
        _ => String::new(),
    }
}

/// A text concerned, with its row and how many there are.
#[derive(Debug, Clone, Default)]
struct First {
    text: String,
    read: String,
    other: String,
    row: usize,
    count: usize,
}

impl First {
    /// Both, the first of them first.
    fn and(self, other: First) -> First {
        let count = self.count + other.count;
        let first = if self.count == 0 || (other.count > 0 && other.row < self.row) {
            other
        } else {
            self
        };
        First { count, ..first }
    }

    fn add(&mut self, row: usize, text: &str, read: String, other: String) {
        if self.count == 0 {
            (self.text, self.read, self.other, self.row) = (value::truncate(text), read, other, row);
        }
        self.count += 1;
    }
}

/// Most marks of one column that a query replaces.
const MARKS: usize = 16;

/// Looks at the texts of one column whose type is chosen.
#[derive(Debug, Clone)]
pub struct Watch {
    column: String,
    ty: DataType,
    culture: Culture,
    rows: usize,
    swapped: First,
    separator: First,
    groups: First,
    unread: First,
    characters: First,
    zeros: First,
    marks: First,
    /// Dates whose year may be of another calendar, and whether one is of the Gregorian calendar.
    old: First,
    recent: bool,
    /// The marks as they are written, a few.
    marked: Vec<String>,
    /// A date only the culture's order reads; a number only its separators do.
    order_proved: bool,
    separators_proved: bool,
    /// The letters of the language whose code page was taken for the file, when the bytes did not tell one.
    letters: Option<&'static str>,
}

impl Watch {
    /// A column `column` read as `ty` with `culture`.
    pub fn new(column: &str, ty: DataType, culture: Culture) -> Self {
        Self {
            column: column.to_string(),
            ty,
            culture,
            rows: 0,
            swapped: First::default(),
            separator: First::default(),
            groups: First::default(),
            unread: First::default(),
            characters: First::default(),
            zeros: First::default(),
            marks: First::default(),
            old: First::default(),
            recent: false,
            marked: Vec::new(),
            order_proved: false,
            separators_proved: false,
            letters: None,
        }
    }

    /// The same of a file read with the code page of the culture `name` for want of another sign: a letter
    /// its language does not write (`Gdañsk` in a French model) is likely one of another page.
    pub(crate) fn guessed(mut self, name: &str) -> Self {
        self.letters = letters_of(name);
        self
    }

    /// The column's name.
    pub(crate) fn name(&self) -> &str {
        &self.column
    }

    /// The marks for a missing value met in a column of numbers or dates, as they are written.
    pub(crate) fn marks(&self) -> &[String] {
        &self.marked
    }

    /// Whether every text but the marks reads as the column's type, and none as another value than the
    /// one it writes: a number whose groups are not where they should be, a code with zeros in front.
    pub(crate) fn is_sound(&self) -> bool {
        self.unread.count + self.groups.count + self.zeros.count == 0
    }

    /// The remark that the column, of type `ty` but for its marks, is kept as text.
    pub(crate) fn kept(&self, ty: &str) -> Option<Doubt> {
        let f = &self.marks;
        (f.count > 0).then(|| Doubt {
            column: self.column.clone(),
            kind: DoubtKind::Marks,
            text: f.text.clone(),
            read: ty.to_string(),
            other: String::new(),
            row: f.row,
            count: f.count,
            also: Vec::new(),
        })
    }

    /// The same column taken as text: what its characters say is left.
    pub(crate) fn of_text(self) -> Self {
        Self {
            rows: self.rows,
            characters: self.characters,
            ..Self::new(&self.column, DataType::String, self.culture)
        }
    }

    /// Takes the marks as texts made blank by the query: nothing to say of them.
    pub(crate) fn without_marks(mut self) -> Self {
        self.marks = First::default();
        self
    }

    /// The next row's text (`None`: a blank) and the value `read` gives it (`None`: not read).
    pub fn add(&mut self, text: Option<&str>, read: impl FnOnce(&str) -> Option<CellValue>) {
        self.rows += 1;
        let Some(text) = text else { return };
        if !text.is_ascii() && (strange(text) || self.letters.is_some_and(|l| foreign(text, l))) {
            self.characters.add(self.rows, text, String::new(), String::new());
        }
        let t = text.trim();
        if t.is_empty() || matches!(self.ty, DataType::String | DataType::Unknown | DataType::Variant) {
            return;
        }
        if missing(t) {
            if !self.marked.iter().any(|m| m == text) && self.marked.len() < MARKS {
                self.marked.push(text.to_string());
            }
            return self.marks.add(self.rows, text, String::new(), String::new());
        }
        let Some(v) = read(text) else {
            return self.unread.add(self.rows, text, String::new(), String::new());
        };
        match self.ty {
            DataType::DateTime => self.date(t, &v),
            DataType::Int64 | DataType::Double | DataType::Decimal => self.number(t, &v),
            _ => {}
        }
    }

    fn date(&mut self, t: &str, v: &CellValue) {
        if let CellValue::DateTime(x) = v {
            let from = |year: i64| value::ole_date(year, 1, 1).map_or(f64::MIN, |d| d as f64);
            if (from(1250)..from(1501)).contains(x) {
                self.old.add(self.rows, t, shown(v), String::new());
            } else {
                self.recent = true;
            }
        }
        let order = match self.culture.date_order {
            DateOrder::Dmy => DateOrder::Mdy,
            DateOrder::Mdy => DateOrder::Dmy,
            // a year first is followed by the month everywhere
            DateOrder::Ymd => return,
        };
        let other = Culture {
            date_order: order,
            ..self.culture
        };
        let as_written = value::with_century(t, &other);
        let swapped = value::parse_culture_datetime(as_written.as_deref().unwrap_or(t), other);
        match (swapped, v) {
            (Some(o), CellValue::DateTime(x)) if o != *x => {
                let o = CellValue::DateTime(o);
                self.swapped.add(self.rows, t, shown(v), shown(&o));
            }
            // the same day of the same month, 5 May, says nothing
            (Some(_), _) => {}
            // an ISO date says nothing of the others
            (None, _) if value::parse_iso_datetime(t).is_some() => {}
            (None, _) => self.order_proved = true,
        }
    }

    fn number(&mut self, t: &str, v: &CellValue) {
        let c = &self.culture;
        if t.bytes().all(|b| b.is_ascii_digit()) {
            if zero_first(t) {
                self.zeros.add(self.rows, t, shown(v), String::new());
            }
            return;
        }
        let Some(w) = number(t, c) else {
            // an exponent is read by the plain parser; else the groups are not where they should be
            if t.contains(|x| c.groups.contains(x)) {
                self.groups.add(self.rows, t, shown(v), String::new());
            }
            return;
        };
        let decimals = w
            .plain
            .trim_end_matches("e-2")
            .split_once(c.decimal_separator)
            .map(|(whole, f)| (whole.trim_start_matches('-').to_string(), f.to_string()));
        let digits = |s: &str| s.bytes().filter(u8::is_ascii_digit).count();
        // only a comma and a point are read both ways
        let groups = t
            .chars()
            .filter(|x| c.groups.contains(*x) && matches!(x, ',' | '.'))
            .count();
        let x = match v {
            CellValue::Real(x) => *x,
            CellValue::Int(n) => *n as f64,
            CellValue::Decimal(n) => *n as f64 / 10_000.0,
            _ => return,
        };
        let other = match (&decimals, groups) {
            // `1.234`: 1.234, or 1234 elsewhere
            (Some((whole, f)), 0)
                if f.len() == 3 && (1..=3).contains(&whole.len()) && !whole.starts_with('0') =>
            {
                x * 1000.0
            }
            // `1,234`: 1234, or 1.234 elsewhere
            (None, 1) if (4..=6).contains(&digits(&w.plain.replace("e-2", ""))) => x / 1000.0,
            (None, 0) => return,
            _ => {
                self.separators_proved = true;
                return;
            }
        };
        self.separator
            .add(self.rows, t, shown(v), shown(&CellValue::Real(other)));
    }
}

/// Whether `t` is digits after a zero (`01001`, `007`).
pub(crate) fn zero_first(t: &str) -> bool {
    t.len() > 1 && t.starts_with('0') && t.bytes().all(|b| b.is_ascii_digit())
}

/// Words written for a value that is missing.
const MISSING: [&str; 27] = [
    "na",
    "n/a",
    "n.a",
    "n.a.",
    "n. a.",
    "#n/a",
    "#na",
    "nan",
    "null",
    "(null)",
    "<null>",
    "\\n",
    "none",
    "nil",
    "nd",
    "n/d",
    "n.d",
    "n.d.",
    "s/d",
    "s.d.",
    "k.a.",
    "k. a.",
    "b.d.",
    "missing",
    "no data",
    "not available",
    "unknown",
];

/// Whether `t` is written where a value is missing: `NA`, `n/a`, `null`, or a sign alone or repeated (`-`,
/// `..`, `*`, `:`). What it stands for is the file's to say, so nothing is made of it without a word.
pub(crate) fn missing(t: &str) -> bool {
    let t = t.trim();
    // most cells: a number, a date, a longer text
    if t.len() > 15 || t.bytes().next().is_none_or(|b| b.is_ascii_digit()) {
        return false;
    }
    let sign = |c: char| {
        matches!(
            c,
            '-' | '–' | '—' | '\u{2212}' | '.' | '…' | '*' | '?' | ':' | '/' | '#'
        )
    };
    let first = t.chars().next();
    (first.is_some_and(sign) && t.chars().count() <= 4 && t.chars().all(|c| Some(c) == first))
        || MISSING.iter().any(|w| t.eq_ignore_ascii_case(w))
}

/// Whether a text holds a character that replaced one that could not be read, or a sign or a capital
/// where a word has a small letter (`z³oty`, `£ódŸ`), which another code page writes as a letter.
fn strange(text: &str) -> bool {
    if text.contains('\u{fffd}') {
        return true;
    }
    let sign = |c: char| matches!(u32::from(c), 0x80..=0x9f | 0xa1..=0xa9 | 0xab | 0xac | 0xae..=0xb1 | 0xb3 | 0xb6 | 0xb8 | 0xb9 | 0xbb..=0xbf);
    let mut last = ['\n'; 2];
    for c in text.chars() {
        let [before, mark] = last;
        let inside = before.is_alphabetic() && sign(mark) && c.is_alphabetic();
        // a word starts with neither of these two signs, but a price may (`£k`)
        let first = matches!(before, '£' | '¥') && mark.is_alphabetic() && c.is_alphabetic();
        let capital = mark.is_lowercase() && matches!(c, 'Ÿ' | 'Œ' | 'Š' | 'Ž');
        if inside || first || capital {
            return true;
        }
        last = [mark, c];
    }
    false
}

/// The letters beside `a` to `z` that the language of the culture `name` writes; `None` for one not listed. The
/// texts of an English file hold the names of any country, so only letters rare in them are left out.
fn letters_of(name: &str) -> Option<&'static str> {
    let language = name.split(['-', '_']).next()?.to_ascii_lowercase();
    Some(match language.as_str() {
        "en" => "àáâäåæçèéêëíîïñóôöøùúûüœ",
        "fr" => "àâäæçèéêëîïôöùûüÿœ",
        "de" => "äöüßéèêàâ",
        "es" => "áéíñóúü",
        "pt" => "àáâãçéêíóôõúü",
        "it" => "àáèéìíîòóùú",
        "nl" => "áäèéêëíïóöúü",
        "sv" | "fi" => "àáäåéöü",
        "da" | "nb" | "nn" | "no" => "àåæéèêòóôøäöü",
        "pl" => "ąćęłńóśźż",
        "cs" | "sk" => "áäčďéěíĺľňóôŕřšťúůýž",
        "hu" => "áéíóöőúüű",
        _ => return None,
    })
}

/// Whether `text` has a letter that is not one of `letters`, nor of `a` to `z`.
fn foreign(text: &str, letters: &str) -> bool {
    let other = |c: char| !c.to_lowercase().all(|l| letters.contains(l));
    text.chars()
        .any(|c| !c.is_ascii() && c.is_alphabetic() && other(c))
}

/// The remarks on the columns of one file. `told`: the caller gave the file's culture, so what the
/// texts may be elsewhere is not asked.
pub fn doubts(columns: Vec<Watch>, told: bool) -> Vec<Doubt> {
    let order = told || columns.iter().any(|w| w.order_proved);
    let separators = told || columns.iter().any(|w| w.separators_proved);
    let mut out = Vec::new();
    for w in columns {
        let all = [
            (DoubtKind::Groups, w.groups, true),
            (DoubtKind::Separator, w.separator, !separators),
            (DoubtKind::DayMonth, w.swapped, !order),
            (DoubtKind::Unread, w.unread.and(w.marks), true),
            (DoubtKind::Characters, w.characters, true),
            (DoubtKind::Zeros, w.zeros, true),
            (DoubtKind::Calendar, w.old, !w.recent),
        ];
        for (kind, f, asked) in all {
            if !asked || f.count == 0 {
                continue;
            }
            let of_the_file = matches!(
                kind,
                DoubtKind::Separator | DoubtKind::DayMonth | DoubtKind::Calendar
            );
            let same = |d: &&mut Doubt| of_the_file && d.kind == kind;
            if let Some(d) = out.iter_mut().find(same) {
                d.also.push(w.column.clone());
            } else {
                out.push(Doubt {
                    column: w.column.clone(),
                    kind,
                    text: f.text,
                    read: f.read,
                    other: f.other,
                    row: f.row,
                    count: f.count,
                    also: Vec::new(),
                });
            }
        }
    }
    out
}
