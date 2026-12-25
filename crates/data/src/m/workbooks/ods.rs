//! OpenDocument sheets (`.ods`): the tables of `content.xml` (OASIS OpenDocument 1.2, Part 1,
//! chapter 9), whose rows and cells may be written once for as many as they stand for. A repeated
//! cell is given as often as it is repeated when it holds a value; blank ones are passed over at
//! once, however many they are.
//!
//! Role: parse excel row xml

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use super::{Cell, Globals, Held, Name, SheetInfo, Wrong};
use crate::m::lib::source::{TableDef, find_part, part};
use crate::m::xml::{self, Lexer, Tok};

/// The elements of a table that hold cells or texts that are not the sheet's.
const ASIDE: &[&str] = &["shapes", "forms", "table-source", "named-expressions", "scenario"];
/// The most blanks one `text:s` stands for: a cell holds no more characters.
const BLANKS: usize = 32_767;

const TOO_MANY: Wrong = Wrong::TooLarge("the cells of a sheet are repeated too many times");

/// Whether the package is an OpenDocument sheet.
pub(super) fn is_one(pkg: &bicraft_opc::Package) -> Result<bool, Wrong> {
    let kind = part(pkg, "mimetype");
    let kind = kind.as_deref().map(str::trim);
    let Some(kind) = kind.and_then(|k| k.strip_prefix("application/vnd.oasis.opendocument.")) else {
        return Ok(false);
    };
    // the parts of a document protected by a password say how they are encrypted (Part 3, 3.4)
    let manifest = part(pkg, "META-INF/manifest.xml").unwrap_or_default();
    if xml::Reader::new(&manifest).any(|e| matches!(e, xml::Event::Start(n, _) if n == "encryption-data")) {
        return Err(Wrong::Locked);
    }
    if !kind.starts_with("spreadsheet") {
        return Err(Wrong::Unsupported("an OpenDocument file that is no spreadsheet"));
    }
    match find_part(pkg, "content.xml") {
        Some(_) => Ok(true),
        None => Err(Wrong::Damaged("it has no content")),
    }
}

struct Sheet {
    /// Where its rows are in the text.
    rows: Range<usize>,
    tables: Vec<TableDef>,
}

pub(crate) struct Ods {
    text: String,
    sheets: Vec<Sheet>,
    budget: u64,
}

/// The value of the attribute `name`, its prefix included.
fn attr<'a>(a: &'a str, name: &str) -> Option<Cow<'a, str>> {
    let mut found = None;
    xml::each_attr_named(a, |n, v| {
        if n == name {
            found = Some(xml::unescape_cow(v));
        }
        found.is_none()
    });
    found
}

fn times(a: &str, name: &str) -> u32 {
    let n = attr(a, name).and_then(|n| n.trim().parse::<u32>().ok());
    n.unwrap_or(1).max(1)
}

pub(super) fn open(pkg: &bicraft_opc::Package, budget: u64) -> Result<(Globals, Ods), Wrong> {
    let text = part(pkg, "content.xml")
        .ok_or(Wrong::Damaged("its content is not text"))?
        .into_owned();
    let mut g = Globals {
        // a number, and a time of day or a duration (a serial number shown as one)
        formats: vec![0, 21],
        ..Globals::default()
    };
    let mut sheets: Vec<Sheet> = Vec::new();
    let mut ranges: Vec<(String, String)> = Vec::new();
    let mut headless: HashSet<String> = HashSet::new();
    let mut hidden: HashSet<String> = HashSet::new();
    let mut style = String::new();
    let mut found: Vec<(Name, String)> = Vec::new();
    // the table being read: inside how many (a drawing on a sheet may hold tables of its own),
    // its name and style, where its rows start, whether it keeps another file's cells
    let mut depth = 0usize;
    let mut head = (String::new(), false, 0usize);
    // and the names read before it
    let mut linked = false;
    let mut before = 0;
    let mut lex = Lexer::new(&text);
    while let Some(tok) = lex.next_tok() {
        match tok {
            Tok::Start("style", a, _) => {
                style = attr(a, "style:name").unwrap_or_default().into_owned();
            }
            Tok::Start("table-properties", a, _) => {
                if attr(a, "table:display").as_deref() == Some("false") {
                    hidden.insert(std::mem::take(&mut style));
                }
            }
            Tok::Start("table", a, closed) => {
                if depth == 0 {
                    let of = attr(a, "table:style-name").unwrap_or_default();
                    let name = attr(a, "table:name").unwrap_or_default().into_owned();
                    head = (name, hidden.contains(&*of), lex.at());
                    linked = false;
                    before = found.len();
                }
                if !closed {
                    depth += 1;
                } else if depth == 0 {
                    let (name, hidden, at) = std::mem::take(&mut head);
                    g.sheets.push(SheetInfo { name, hidden });
                    sheets.push(Sheet {
                        rows: at..at,
                        tables: Vec::new(),
                    });
                }
            }
            // the day a time of day or a duration is counted from
            Tok::Start("null-date", a, _) => {
                g.date1904 = attr(a, "table:date-value").is_some_and(|d| d.starts_with("1904"));
            }
            Tok::Start("table-source", ..) if depth == 1 => linked = true,
            Tok::End("table") if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    let (name, hidden, at) = std::mem::take(&mut head);
                    if linked {
                        // the cells kept of another file's sheet, for the formulas that read it
                        found.truncate(before);
                        continue;
                    }
                    g.sheets.push(SheetInfo { name, hidden });
                    sheets.push(Sheet {
                        rows: at..lex.at(),
                        tables: Vec::new(),
                    });
                }
            }
            Tok::Start("named-range", a, _) if depth < 2 => {
                let range = attr(a, "table:cell-range-address")
                    .unwrap_or_default()
                    .into_owned();
                let name = Name {
                    name: attr(a, "table:name").unwrap_or_default().into_owned(),
                    hidden: false,
                    local: (depth == 1).then_some(sheets.len()),
                    text: String::new(),
                };
                found.push((name, range));
            }
            Tok::Start("database-range", a, _) if depth == 0 => {
                let name = attr(a, "table:name").unwrap_or_default().into_owned();
                // (the filter of a sheet that is no named range)
                if name.starts_with("__Anonymous") {
                    continue;
                }
                if attr(a, "table:contains-header").as_deref() == Some("false") {
                    headless.insert(name.clone());
                }
                ranges.push((
                    name,
                    attr(a, "table:target-range-address")
                        .unwrap_or_default()
                        .into_owned(),
                ));
            }
            _ => {}
        }
    }
    let places: HashMap<&str, usize> = g
        .sheets
        .iter()
        .enumerate()
        .map(|(i, s)| (s.name.as_str(), i))
        .collect();
    for (name, range) in ranges {
        let Some((sheet, rows, cols)) = range_of(&range) else {
            continue;
        };
        if let Some(s) = places.get(sheet.as_str()).and_then(|i| sheets.get_mut(*i)) {
            let corner = |r: u32, c: u32| (r as usize, c as usize);
            s.tables.push(TableDef {
                headless: headless.contains(&name).then(Vec::new),
                name,
                from: corner(rows.0, cols.0),
                to: corner(rows.1, cols.1),
            });
        }
    }
    g.names = found
        .into_iter()
        .filter_map(|(n, range)| {
            let (sheet, rows, cols) = range_of(&range)?;
            let text = super::range_text(&sheet, rows, cols, (super::LAST_ROW, super::LAST_COL));
            Some(Name { text, ..n })
        })
        .collect();
    Ok((g, Ods { text, sheets, budget }))
}

type Span = (u32, u32);

/// A sheet, rows and columns of a range address (`$'My sheet'.$A$1:.$B$4`, whole columns
/// `$S.$A:.$B` or whole rows `$S.$1:.$4`); `None`: anything else, a range over several sheets too.
fn range_of(text: &str) -> Option<(String, Span, Span)> {
    let (sheet, rest) = sheet_of(text.trim())?;
    let sheet = sheet?;
    let (a, b) = match rest.split_once(':') {
        Some((a, b)) => {
            let (other, b) = sheet_of(b)?;
            if other.is_some_and(|o| o != sheet) {
                return None;
            }
            (a, b)
        }
        None => (rest, rest),
    };
    let (a, b) = (corner(a)?, corner(b)?);
    let span = |x: Option<u32>, y: Option<u32>, last: u32| match (x, y) {
        (None, None) => Some((0, last)),
        (Some(x), Some(y)) => Some((x.min(y), x.max(y))),
        _ => None,
    };
    let (rows, cols) = (span(a.0, b.0, super::LAST_ROW)?, span(a.1, b.1, super::LAST_COL)?);
    Some((sheet, rows, cols))
}

/// The sheet's name before the point of an address (`None` inside: the address starts with the
/// point), and what follows it.
fn sheet_of(text: &str) -> Option<(Option<String>, &str)> {
    let t = text.strip_prefix('$').unwrap_or(text);
    let Some(quoted) = t.strip_prefix('\'') else {
        // (an unquoted name has no point)
        let (name, rest) = t.split_once('.')?;
        return Some(((!name.is_empty()).then(|| name.to_string()), rest));
    };
    let mut name = String::new();
    let mut from = quoted;
    loop {
        let (piece, rest) = from.split_once('\'')?;
        name.push_str(piece);
        if let Some(r) = rest.strip_prefix('.') {
            return Some((Some(name), r));
        }
        // a quote in the name is doubled
        from = rest.strip_prefix('\'')?;
        name.push('\'');
    }
}

/// A corner's row and column, 0-based; one of them is `None` in a whole column or row.
fn corner(text: &str) -> Option<(Option<u32>, Option<u32>)> {
    let t: String = text.chars().filter(|c| *c != '$').collect();
    let n = t.bytes().take_while(u8::is_ascii_alphabetic).count();
    let (letters, number) = (t.get(..n)?, t.get(n..)?);
    let col = letters.bytes().try_fold(0u32, |c, b| {
        c.checked_mul(26)?
            .checked_add(u32::from(b.to_ascii_uppercase() - b'A') + 1)
    })?;
    let row = match number {
        "" => None,
        d => Some(d.parse::<u32>().ok()?.checked_sub(1)?),
    };
    let col = col.checked_sub(1);
    let inside = row.is_none_or(|r| r <= super::LAST_ROW) && col.is_none_or(|c| c <= super::LAST_COL);
    ((row.is_some() || col.is_some()) && inside).then_some((row, col))
}

impl Ods {
    pub(super) fn cells(&self, sheet: usize) -> Option<Cells<'_>> {
        let rows = self.text.get(self.sheets.get(sheet)?.rows.clone())?;
        Some(Cells {
            lex: Lexer::piece(rows, true),
            row: 0,
            next_row: 0,
            repeat: 0,
            cells: Vec::new(),
            at: (0, 0),
            budget: self.budget,
        })
    }

    pub(super) fn tables(&self, sheet: usize) -> Vec<TableDef> {
        let all = self.sheets.get(sheet).map(|s| s.tables.as_slice());
        all.unwrap_or_default().to_vec()
    }
}

/// A cell that holds a value, for the columns it stands for.
struct Run<'a> {
    col: u32,
    times: u32,
    style: u32,
    value: Held<'a>,
}

/// The cells of a sheet that hold a value.
pub(super) struct Cells<'a> {
    lex: Lexer<'a>,
    /// The row given, the one after those the row read stands for, and how many are left to give.
    row: u32,
    next_row: u32,
    repeat: u32,
    cells: Vec<Run<'a>>,
    /// The cell to give next: its place in `cells`, its place among those it stands for.
    at: (usize, u32),
    /// The bytes repeated cells may still take.
    budget: u64,
}

impl<'a> Cells<'a> {
    pub(super) fn next(&mut self) -> Result<Option<Cell<'_>>, Wrong> {
        loop {
            if self.repeat > 0 {
                let (i, k) = self.at;
                if self.cells.get(i).is_some_and(|c| k < c.times) {
                    self.at.1 = k + 1;
                    break;
                }
                if i + 1 < self.cells.len() {
                    self.at = (i + 1, 0);
                    continue;
                }
                self.repeat -= 1;
                self.row = self.row.saturating_add(1);
                self.at = (0, 0);
                continue;
            }
            if !self.read_row()? {
                return Ok(None);
            }
        }
        let (i, next) = self.at;
        let Some(c) = self.cells.get(i) else {
            return Ok(None);
        };
        Ok(Some(Cell {
            row: self.row,
            col: c.col.saturating_add(next.saturating_sub(1)),
            style: c.style,
            value: c.value.lent(),
        }))
    }

    fn spend(&mut self, bytes: u64) -> Result<(), Wrong> {
        self.budget = self.budget.checked_sub(bytes).ok_or(TOO_MANY)?;
        Ok(())
    }

    /// Reads the next row that holds a value; false at the end of the sheet.
    fn read_row(&mut self) -> Result<bool, Wrong> {
        self.cells.clear();
        while let Some(tok) = self.lex.next_tok() {
            let (n, a, closed) = match tok {
                Tok::Start(n, a, closed) => (n, a, closed),
                _ => continue,
            };
            if ASIDE.contains(&n) {
                if !closed {
                    self.pass(n);
                }
                continue;
            }
            if n != "table-row" {
                continue;
            }
            let times = times(a, "table:number-rows-repeated");
            let row = self.next_row;
            self.next_row = row.saturating_add(times);
            if closed {
                continue;
            }
            self.read_cells()?;
            if row > super::LAST_ROW {
                return Ok(false);
            }
            if self.cells.is_empty() {
                continue;
            }
            self.row = row;
            self.repeat = times.min(super::LAST_ROW - row + 1);
            self.at = (0, 0);
            // what the row's cells take each time they are given again
            let each = self.cells.iter().map(|c| u64::from(c.times) * c.value.size());
            let each = each.sum::<u64>();
            let once = self.cells.iter().map(|c| c.value.size()).sum::<u64>();
            self.spend(each.saturating_mul(u64::from(self.repeat)).saturating_sub(once))?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Passes over an element whose start tag was read.
    fn pass(&mut self, name: &str) {
        let mut depth = 1usize;
        while depth > 0
            && let Some(tok) = self.lex.next_tok()
        {
            match tok {
                Tok::Start(n, _, false) if n == name => depth += 1,
                Tok::End(n) if n == name => depth -= 1,
                _ => {}
            }
        }
    }

    /// The cells of the row whose start tag was read, to its end tag.
    fn read_cells(&mut self) -> Result<(), Wrong> {
        let mut col = 0u32;
        while let Some(tok) = self.lex.next_tok() {
            let (a, closed) = match tok {
                Tok::End("table-row") => break,
                Tok::Start("table-cell" | "covered-table-cell", a, closed) => (a, closed),
                _ => continue,
            };
            let times = times(a, "table:number-columns-repeated");
            let text = if closed { String::new() } else { self.read_text()? };
            let from = col;
            col = col.saturating_add(times);
            if from > super::LAST_COL {
                continue;
            }
            if let Some((style, value)) = held(a, text) {
                self.cells.push(Run {
                    col: from,
                    times: times.min(super::LAST_COL - from + 1),
                    style,
                    value,
                });
            }
        }
        Ok(())
    }

    /// The text of the cell whose start tag was read, to its end tag: its own paragraphs, a line
    /// each; not those of a comment, a drawing or a table inside it.
    fn read_text(&mut self) -> Result<String, Wrong> {
        let mut out = String::new();
        let mut paragraphs = 0;
        while let Some(tok) = self.lex.next_tok() {
            match tok {
                Tok::End("table-cell" | "covered-table-cell") => break,
                Tok::Start("p" | "h", _, closed) => {
                    if paragraphs > 0 {
                        out.push('\n');
                    }
                    paragraphs += 1;
                    if !closed {
                        self.read_paragraph(&mut out)?;
                    }
                }
                Tok::Start(n, _, false) => self.pass(n),
                _ => {}
            }
        }
        Ok(out)
    }

    fn read_paragraph(&mut self, out: &mut String) -> Result<(), Wrong> {
        while let Some(tok) = self.lex.next_tok() {
            match tok {
                Tok::End("p" | "h") => break,
                // (blanks and line breaks as they are: OpenDocument reads several as one blank, but
                // LibreOffice writes a cell's so, and reads them back so)
                Tok::Text(t) => out.push_str(&xml::unescape_cow(t)),
                Tok::CData(t) => out.push_str(t),
                Tok::Start("s", a, _) => {
                    let n = attr(a, "text:c").and_then(|n| n.parse::<usize>().ok());
                    let n = n.unwrap_or(1).min(BLANKS);
                    self.spend(n as u64)?;
                    out.extend(std::iter::repeat_n(' ', n));
                }
                Tok::Start("tab", ..) => out.push('\t'),
                Tok::Start("line-break", ..) => out.push('\n'),
                // a comment, a note, a drawing, the phonetic text over another
                Tok::Start(
                    n @ ("annotation" | "note" | "ruby-text" | "frame" | "custom-shape" | "g"),
                    _,
                    false,
                ) => self.pass(n),
                _ => {}
            }
        }
        Ok(())
    }
}

/// What a cell holds: its format (an index into the workbook's) and value, from its attributes
/// and text; `None`: nothing.
fn held(a: &str, text: String) -> Option<(u32, Held<'_>)> {
    let kind = attr(a, "office:value-type")?;
    Some(match &*kind {
        "float" | "percentage" | "currency" => (0, Held::Digits(attr(a, "office:value")?)),
        "boolean" => (
            0,
            Held::Logical(attr(a, "office:boolean-value")?.trim() == "true"),
        ),
        "date" => (0, Held::Moment(attr(a, "office:date-value")?)),
        "time" => match days(attr(a, "office:time-value")?.trim()) {
            Some(d) => (1, super::number(d)),
            None => (0, Held::Text(text.into())),
        },
        // (an error is a text, which an attribute of the file's writer tells from another)
        "string" if attr(a, "calcext:value-type").as_deref() == Some("error") => {
            // LibreOffice's own errors, as it writes them to an .xlsx
            let text = match &*text {
                "Err:523" => "#N/A",
                t if t.starts_with("Err:") => "#VALUE!",
                t => t,
            };
            (0, Held::Error(text.to_string().into()))
        }
        "string" => {
            let own = attr(a, "office:string-value").filter(|t| !t.is_empty());
            let t = own.unwrap_or(text.into());
            if t.is_empty() {
                return None;
            }
            (0, Held::Text(t))
        }
        _ => return None,
    })
}

/// The days of a duration (`PT36H30M15.5S`, `-P1DT2H`).
fn days(text: &str) -> Option<f64> {
    let (sign, t) = match text.strip_prefix('-') {
        Some(t) => (-1.0, t),
        None => (1.0, text),
    };
    let t = t.strip_prefix('P')?;
    let (date, time) = t.split_once('T').unwrap_or((t, ""));
    let mut seconds = 0.0;
    for (mut rest, units) in [
        (date, &[('D', 86_400.0)][..]),
        (time, &[('H', 3600.0), ('M', 60.0), ('S', 1.0)]),
    ] {
        while !rest.is_empty() {
            let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.')?;
            let (n, unit) = rest.split_at(end);
            let unit = unit.chars().next()?;
            let (_, size) = units.iter().find(|(u, _)| *u == unit)?;
            seconds += n.parse::<f64>().ok()? * size;
            rest = rest.get(end + 1..)?;
        }
    }
    Some(sign * seconds / 86_400.0)
}

impl Held<'_> {
    /// The same value, its text borrowed.
    fn lent(&self) -> Held<'_> {
        let lent = |t| Cow::Borrowed(t);
        match self {
            Held::Number(n) => Held::Number(*n),
            Held::Logical(b) => Held::Logical(*b),
            Held::Shared(i) => Held::Shared(*i),
            Held::Digits(t) => Held::Digits(lent(&**t)),
            Held::Moment(t) => Held::Moment(lent(&**t)),
            Held::Text(t) => Held::Text(lent(&**t)),
            Held::Error(t) => Held::Error(lent(&**t)),
        }
    }

    /// The bytes it takes once read, about.
    fn size(&self) -> u64 {
        match self {
            Held::Text(t) | Held::Error(t) => 16 + t.len() as u64,
            _ => 16,
        }
    }
}
