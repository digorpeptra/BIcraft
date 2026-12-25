//! Workbooks of Excel 97 to 2003 ([MS-XLS], records of version 8) and of Excel 5 and 95 (version 5:
//! texts in the workbook's code page, no shared strings), in a compound file or as the bare
//! records some programs write.
//!
//! Role: parse excel row (legacy)

use std::borrow::Cow;
use std::ops::Range;
use std::rc::Rc;

use super::{Cell, Globals, Held, Name, SheetInfo, Wrong, cfb, f64_at, u16_at, u32_at};
use crate::m::lib::source::TableDef;

// the records read ([MS-XLS] 2.3)
const BOF: u16 = 0x0809;
const EOF: u16 = 0x000A;
const CONTINUE: u16 = 0x003C;
const FILE_PASS: u16 = 0x002F;
const CODE_PAGE: u16 = 0x0042;
const DATE_1904: u16 = 0x0022;
const BOUND_SHEET: u16 = 0x0085;
const FORMAT: u16 = 0x041E;
const XF: u16 = 0x00E0;
const SST: u16 = 0x00FC;
const LBL: u16 = 0x0018;
const SUP_BOOK: u16 = 0x01AE;
const EXTERN_SHEET: u16 = 0x0017;
const NUMBER: u16 = 0x0203;
const RK: u16 = 0x027E;
const MUL_RK: u16 = 0x00BD;
const LABEL_SST: u16 = 0x00FD;
const LABEL: u16 = 0x0204;
const RSTRING: u16 = 0x00D6;
const BOOL_ERR: u16 = 0x0205;
const FORMULA: u16 = 0x0006;
const STRING: u16 = 0x0207;
const FEATURE_11: u16 = 0x0872;
const FEATURE_12: u16 = 0x0878;
const LIST_12: u16 = 0x0877;
const CONTINUE_FRT_11: u16 = 0x0875;

const CUT: Wrong = Wrong::Damaged("a record of the workbook is cut short");

/// The last row and column of a sheet, 0-based.
const LAST: (u32, u32) = (0xFFFF, 0xFF);

/// The records of a stream, from a place in it: each one's kind and data.
#[derive(Clone)]
struct Records<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Records<'a> {
    fn next(&mut self) -> Result<Option<(u16, &'a [u8])>, Wrong> {
        let Some(kind) = u16_at(self.data, self.at) else {
            return Ok(None);
        };
        let len = usize::from(u16_at(self.data, self.at.saturating_add(2)).ok_or(CUT)?);
        let from = self.at.saturating_add(4);
        let body = self.data.get(from..from.saturating_add(len)).ok_or(CUT)?;
        self.at = from.saturating_add(len);
        Ok(Some((kind, body)))
    }

    /// `first` and the data of the records of kind `more` that follow.
    fn joined(&mut self, first: &'a [u8], more: u16) -> Result<Vec<&'a [u8]>, Wrong> {
        let mut all = vec![first];
        while u16_at(self.data, self.at) == Some(more) {
            if let Some((_, body)) = self.next()? {
                all.push(body);
            }
        }
        Ok(all)
    }
}

/// How a stream's texts are written: of version 8, else in a code page.
#[derive(Clone, Copy)]
struct Texts {
    biff8: bool,
    page: i64,
}

impl Texts {
    fn decode(self, b: &[u8]) -> String {
        let western = match self.page {
            10000 => encoding_rs::MACINTOSH,
            _ => encoding_rs::WINDOWS_1252,
        };
        crate::codepage::decode(b, self.page)
            .unwrap_or_else(|| western.decode_without_bom_handling(b).0.into_owned())
    }

    /// The text of `n` characters at the start of `b`, in version 8 after the byte that says how
    /// wide they are; and its length in bytes.
    fn chars(self, b: &[u8], n: usize) -> Option<(String, usize)> {
        if !self.biff8 {
            return Some((self.decode(b.get(..n)?), n));
        }
        let wide = b.first()? & 1 != 0;
        let len = if wide { n * 2 } else { n };
        let c = b.get(1..len + 1)?;
        let text = if wide { super::utf16(c) } else { latin(c) };
        Some((text, len + 1))
    }

    /// The text at the start of `b` after its length, of two bytes; and its length in bytes.
    fn long(self, b: &[u8]) -> Option<(String, usize)> {
        let (t, n) = self.chars(b.get(2..)?, usize::from(u16_at(b, 0)?))?;
        Some((t, n + 2))
    }

    /// The text at the start of `b` after its length, of one byte.
    fn short(self, b: &[u8]) -> Option<String> {
        Some(self.chars(b.get(1..)?, usize::from(*b.first()?))?.0)
    }
}

/// The characters below U+0100, a byte each.
fn latin(b: &[u8]) -> String {
    b.iter().map(|c| char::from(*c)).collect()
}

/// Data cut into records, whose texts say again how wide their characters are where a record
/// starts ([MS-XLS] 2.5.293).
struct Pieces<'a> {
    all: Vec<&'a [u8]>,
    piece: usize,
    at: usize,
}

impl<'a> Pieces<'a> {
    fn new(all: Vec<&'a [u8]>) -> Self {
        Pieces { all, piece: 0, at: 0 }
    }

    /// What is left of the piece being read, the next one when nothing is.
    fn rest(&mut self) -> Option<&'a [u8]> {
        loop {
            let p = self.all.get(self.piece)?;
            match p.get(self.at..) {
                Some(r) if !r.is_empty() => return Some(r),
                _ => {
                    self.piece += 1;
                    self.at = 0;
                }
            }
        }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let b = self.rest()?.get(..n)?;
        self.at += n;
        Some(b)
    }

    fn skip(&mut self, mut n: usize) -> Option<()> {
        while n > 0 {
            let k = self.rest()?.len().min(n);
            self.at += k;
            n -= k;
        }
        Some(())
    }

    fn chars(&mut self, n: usize, mut wide: bool) -> Option<String> {
        let mut units: Vec<u16> = Vec::new();
        while units.len() < n {
            if self.at > 0 && self.all.get(self.piece).is_some_and(|p| p.len() <= self.at) {
                wide = self.rest()?.first()? & 1 != 0;
                self.at = 1;
            }
            let rest = self.all.get(self.piece)?.get(self.at..)?;
            let left = n - units.len();
            let k = if wide {
                let c = rest.as_chunks::<2>().0.iter().take(left);
                let k = c.len() * 2;
                units.extend(c.filter_map(|c| u16_at(c, 0)));
                k
            } else {
                units.extend(rest.iter().take(left).map(|b| u16::from(*b)));
                rest.len().min(left)
            };
            self.at += k;
            if k == 0 && !rest.is_empty() {
                return None;
            }
        }
        Some(String::from_utf16_lossy(&units))
    }

    /// A shared string: its characters, the runs of its formats and its phonetic text left out.
    fn rich(&mut self) -> Option<String> {
        let n = usize::from(u16_at(self.take(2)?, 0)?);
        let flags = *self.take(1)?.first()?;
        let runs = match flags & 8 {
            0 => 0,
            _ => usize::from(u16_at(self.take(2)?, 0)?) * 4,
        };
        let phonetic = match flags & 4 {
            0 => 0,
            _ => u32_at(self.take(4)?, 0)? as usize,
        };
        let t = self.chars(n, flags & 1 != 0)?;
        self.skip(runs)?;
        self.skip(phonetic)?;
        Some(t)
    }
}

/// The bytes a stream of records starts with: a BOF of version 5 or 8.
pub(super) fn is_stream(b: &[u8]) -> bool {
    matches!(b, [0x09, 0x08, 4..=16, 0, 0, 5 | 6, ..]) || old_stream(b)
}

/// Whether records start as those of Excel 2 to 4 do.
fn old_stream(b: &[u8]) -> bool {
    matches!(
        b,
        [0x09, 0 | 2 | 4, 4 | 6, 0, _, _, 0x10 | 0x20 | 0x40, 0, ..] | [0x09, 4, 6, 0, _, _, 0, 1, ..]
    )
}

pub(crate) struct Xls {
    data: Vec<u8>,
    texts: Texts,
    /// Where each sheet's records are.
    places: Vec<Range<usize>>,
}

pub(super) fn open(bytes: &[u8]) -> Result<(Globals, Xls), Wrong> {
    let data = if cfb::is_compound(bytes) {
        let c = cfb::Compound::open(bytes)?;
        // a workbook protected by a password holds its package in a stream of its own
        // ([MS-OFFCRYPTO] 2.3.4.4)
        if c.has("EncryptedPackage") {
            return Err(Wrong::Locked);
        }
        // (a file for both Excel 95 and 97 has both streams)
        match c.stream("Workbook")? {
            Some(d) => d,
            None => c
                .stream("Book")?
                .ok_or(Wrong::Damaged("its compound file holds no workbook"))?,
        }
    } else {
        bytes.to_vec()
    };
    if old_stream(&data) {
        return Err(Wrong::Unsupported(
            "a workbook of Excel 4 or older; save it as .xlsx",
        ));
    }
    globals(data)
}

/// Where a name's sheet numbers lead: each entry of the external sheets' table that is one sheet
/// of this workbook.
#[derive(Default)]
struct Links {
    /// Which supporting links are this workbook itself.
    own: Vec<bool>,
    sheets: Vec<(usize, u16, u16)>,
}

impl Links {
    fn sheet(&self, i: u16) -> Option<usize> {
        let (book, from, to) = *self.sheets.get(usize::from(i))?;
        let own = self.own.get(book).copied().unwrap_or(false);
        (own && from == to && from < 0x8000).then_some(usize::from(from))
    }
}

/// A defined name, before every sheet is known.
struct Raw<'a> {
    name: String,
    hidden: bool,
    local: Option<usize>,
    formula: &'a [u8],
}

fn globals(data: Vec<u8>) -> Result<(Globals, Xls), Wrong> {
    let mut g = Globals::default();
    let mut starts = Vec::new();
    let mut texts = Texts {
        biff8: true,
        page: 1252,
    };
    {
        let mut r = Records { data: &data, at: 0 };
        match r.next()? {
            Some((BOF, b)) if u16_at(b, 2) == Some(5) => texts.biff8 = u16_at(b, 0) == Some(0x0600),
            _ => return Err(Wrong::Damaged("its records do not start as a workbook's")),
        }
        let mut links = Links::default();
        let mut names: Vec<Raw<'_>> = Vec::new();
        while let Some((kind, b)) = r.next()? {
            match kind {
                EOF => break,
                FILE_PASS => return Err(Wrong::Locked),
                CODE_PAGE => {
                    texts.page = match u16_at(b, 0).ok_or(CUT)? {
                        0x8000 => 10000,
                        0x8001 => 1252,
                        p => i64::from(p),
                    };
                }
                DATE_1904 => g.date1904 = u16_at(b, 0) == Some(1),
                BOUND_SHEET => {
                    // (a Visual Basic module is no sheet)
                    let start = u32_at(b, 0).ok_or(CUT)?;
                    let name = b.get(6..).and_then(|b| texts.short(b)).ok_or(CUT)?;
                    let module = b.get(5) == Some(&6);
                    g.sheets.push(SheetInfo {
                        name,
                        hidden: module || b.get(4).is_some_and(|s| s & 3 != 0),
                    });
                    starts.push(if module { usize::MAX } else { start as usize });
                }
                FORMAT => {
                    let code = b.get(2..).and_then(|b| match texts.biff8 {
                        true => texts.long(b).map(|(t, _)| t),
                        false => texts.short(b),
                    });
                    g.codes
                        .push((u32::from(u16_at(b, 0).ok_or(CUT)?), code.ok_or(CUT)?));
                }
                XF => g.formats.push(u32::from(u16_at(b, 2).ok_or(CUT)?)),
                SST => {
                    let mut p = Pieces::new(r.joined(b, CONTINUE)?);
                    p.skip(8).ok_or(CUT)?;
                    let count = u32_at(b, 4).ok_or(CUT)? as usize;
                    while p.rest().is_some() {
                        match p.rich() {
                            Some(t) => g.shared.push(Rc::from(t)),
                            // (what follows the last text is not one)
                            None if g.shared.len() >= count => break,
                            None => return Err(CUT),
                        }
                    }
                }
                SUP_BOOK => links.own.push(u16_at(b, 2) == Some(0x0401)),
                EXTERN_SHEET if texts.biff8 => {
                    let all = r.joined(b, CONTINUE)?.concat();
                    let n = usize::from(u16_at(&all, 0).ok_or(CUT)?);
                    for x in all.get(2..).unwrap_or(&[]).as_chunks::<6>().0.iter().take(n) {
                        if let (Some(s), Some(a), Some(b)) = (u16_at(x, 0), u16_at(x, 2), u16_at(x, 4)) {
                            links.sheets.push((usize::from(s), a, b));
                        }
                    }
                }
                LBL => names.extend(label(b, texts)),
                _ => {}
            }
        }
        g.names = names
            .into_iter()
            .filter_map(|n| {
                let (sheet, rows, cols) = area(n.formula, texts.biff8, &links)?;
                let sheet = &g.sheets.get(sheet)?.name;
                Some(Name {
                    text: super::range_text(sheet, rows, cols, LAST),
                    name: n.name,
                    hidden: n.hidden,
                    local: n.local,
                })
            })
            .collect();
    }
    let places = places(&starts, data.len())?;
    Ok((g, Xls { data, texts, places }))
}

/// Each sheet's records, from its start to that of the sheet after it in the file, so that none
/// is read as part of several sheets however many a file declares.
fn places(starts: &[usize], end: usize) -> Result<Vec<Range<usize>>, Wrong> {
    let mut order: Vec<usize> = starts.iter().copied().filter(|s| *s != usize::MAX).collect();
    order.sort_unstable();
    if order.windows(2).any(|w| matches!(w, [a, b] if a == b)) {
        return Err(Wrong::Damaged("two sheets start at the same place"));
    }
    let after = |s: usize| {
        let next = order.partition_point(|o| *o <= s);
        order.get(next).copied().unwrap_or(end).min(end)
    };
    Ok(starts.iter().map(|&s| s.min(end)..after(s)).collect())
}

/// A defined name's record ([MS-XLS] 2.4.150); `None`: a macro's or a record cut short.
fn label(b: &[u8], texts: Texts) -> Option<Raw<'_>> {
    let flags = u16_at(b, 0)?;
    if flags & 0x000E != 0 {
        return None;
    }
    let n = usize::from(*b.get(3)?);
    let len = usize::from(u16_at(b, 4)?);
    let rest = b.get(14..)?;
    let (name, used) = texts.chars(rest, n)?;
    let name = match name.chars().next() {
        Some(c) if flags & 0x20 != 0 => super::builtin_name(u32::from(c))?.to_string(),
        _ => name,
    };
    Some(Raw {
        name,
        hidden: flags & 1 != 0,
        local: usize::from(u16_at(b, 8)?).checked_sub(1),
        formula: rest.get(used..used.checked_add(len)?)?,
    })
}

type Span = (u32, u32);

/// The sheet, rows and columns of a formula that is one reference to a range of one sheet of
/// this workbook ([MS-XLS] 2.5.198.28, 2.5.198.85).
fn area(f: &[u8], biff8: bool, links: &Links) -> Option<(usize, Span, Span)> {
    let one = match f.first()? & 0x9F {
        0x1A => true,
        0x1B => false,
        _ => return None,
    };
    let row = |at: usize, mask: u16| u16_at(f, at).map(|r| u32::from(r & mask));
    if biff8 {
        let sheet = links.sheet(u16_at(f, 1)?)?;
        let col = |at: usize| row(at, 0xFF);
        return match (one, f.len()) {
            (true, 7) => Some((sheet, (row(3, 0xFFFF)?, row(3, 0xFFFF)?), (col(5)?, col(5)?))),
            (false, 11) => Some((sheet, (row(3, 0xFFFF)?, row(5, 0xFFFF)?), (col(7)?, col(9)?))),
            _ => None,
        };
    }
    // version 5: a negative number for this workbook, 8 bytes, the first and last sheets, the
    // rows in 14 bits, the columns in a byte
    let (from, to) = (u16_at(f, 11)?, u16_at(f, 13)?);
    if u16_at(f, 1)? < 0x8000 || from != to || from >= 0x8000 {
        return None;
    }
    let col = |at: usize| f.get(at).map(|c| u32::from(*c));
    // (16,384 rows a sheet: the last one is the format's)
    let end = |r: u32| if r == 0x3FFF { LAST.0 } else { r };
    match (one, f.len()) {
        (true, 18) => {
            let r = row(15, 0x3FFF)?;
            Some((usize::from(from), (r, r), (col(17)?, col(17)?)))
        }
        (false, 21) => Some((
            usize::from(from),
            (row(15, 0x3FFF)?, end(row(17, 0x3FFF)?)),
            (col(19)?, col(20)?),
        )),
        _ => None,
    }
}

impl Xls {
    fn records(&self, sheet: usize) -> Option<Records<'_>> {
        let data = self.data.get(self.places.get(sheet)?.clone())?;
        (!data.is_empty()).then_some(Records { data, at: 0 })
    }

    pub(super) fn cells(&self, sheet: usize) -> Option<Cells<'_>> {
        Some(Cells {
            records: self.records(sheet)?,
            texts: self.texts,
            depth: 0,
            many: None,
            formula: None,
            ended: false,
        })
    }

    /// The tables of a sheet ([MS-XLS] 2.4.114, 2.4.115), read up to the first record that does
    /// not read.
    pub(super) fn tables(&self, sheet: usize) -> Vec<TableDef> {
        let mut out: Vec<(u32, TableDef)> = Vec::new();
        let Some(mut r) = self.records(sheet) else {
            return Vec::new();
        };
        let mut depth = 0usize;
        while let Ok(Some((kind, b))) = r.next() {
            match kind {
                BOF => depth += 1,
                EOF if depth <= 1 => break,
                EOF => depth -= 1,
                FEATURE_11 | FEATURE_12 if depth == 1 => {
                    let Ok(parts) = r.joined(b, CONTINUE_FRT_11) else {
                        break;
                    };
                    let mut all = b.to_vec();
                    for p in parts.iter().skip(1) {
                        all.extend_from_slice(p.get(12..).unwrap_or(&[]));
                    }
                    out.extend(table(&all));
                }
                // the name shown, when it is not the table's own (2.5.175)
                LIST_12 if u16_at(b, 12) == Some(2) => {
                    let shown = b.get(18..).and_then(|b| self.texts.long(b));
                    if let (Some(id), Some((name, _))) = (u32_at(b, 14), shown)
                        && !name.is_empty()
                        && let Some((_, t)) = out.iter_mut().find(|(i, _)| *i == id)
                    {
                        t.name = name;
                    }
                }
                _ => {}
            }
        }
        out.into_iter().map(|(_, t)| t).collect()
    }
}

const V8: Texts = Texts {
    biff8: true,
    page: 1252,
};

/// A table's number and what it is, from its whole record.
fn table(b: &[u8]) -> Option<(u32, TableDef)> {
    // the ranges after the header's 27 bytes, then the table's own data
    let ranges = usize::from(u16_at(b, 19)?);
    let at = |i: usize| u16_at(b, 27 + 2 * i).map(usize::from);
    let t = b.get(27 + 8 * ranges..)?;
    // (a cell mapped to an XML element is one too)
    if u16_at(b, 12) != Some(5) || ranges == 0 || u32_at(t, 28)? >> 9 & 1 != 0 {
        return None;
    }
    let (name, used) = V8.long(t.get(64..)?)?;
    let headless = u32_at(t, 8) == Some(0);
    Some((
        u32_at(t, 4)?,
        TableDef {
            headless: headless.then(|| columns(t, 64 + used).unwrap_or_default()),
            name,
            from: (at(0)?, at(2)?),
            to: (at(1)?, at(3)?),
        },
    ))
}

/// The columns' names of a table with no header row, from the number of them at `at`
/// ([MS-XLS] 2.5.113); `None` when one has a part that is not read.
fn columns(t: &[u8], mut at: usize) -> Option<Vec<String>> {
    let source = u32_at(t, 0)?;
    let flags = u32_at(t, 28)?;
    let n = usize::from(u16_at(t, at)?);
    at += 2;
    // the text at `at`, passed
    let text = |at: &mut usize| {
        let (s, used) = V8.long(t.get(*at..)?)?;
        *at += used;
        Some(s)
    };
    // (the names of a provider's cryptography and of an entry come first)
    for bit in [14, 20] {
        if flags >> bit & 1 != 0 {
            text(&mut at)?;
        }
    }
    let mut out = Vec::new();
    for _ in 0..n {
        let (total, column) = (u32_at(t, at + 16)?, u32_at(t, at + 24)?);
        let insert = u32_at(t, at + 28)?;
        at += 36;
        text(&mut at)?;
        out.push(text(&mut at)?);
        at = at.checked_add(total as usize)?.checked_add(insert as usize)?;
        if flags & 2 != 0 {
            at = at.checked_add(u32_at(t, at)? as usize)?.checked_add(6)?;
        }
        // an XML map, a provider's formula, a formula of the total row
        if source == 1 || column & 0b1000_1100 != 0 {
            return None;
        }
        if column >> 10 & 1 != 0 {
            text(&mut at)?;
        }
        if source == 3 {
            at += 4;
        }
        at = at.checked_add(u32_at(t, at)? as usize)?.checked_add(4)?;
        if column >> 9 & 1 != 0 {
            text(&mut at)?;
        }
    }
    Some(out)
}

/// A cell's row, column and format.
type Place = (u32, u32, u32);

fn place(b: &[u8]) -> Option<Place> {
    Some((
        u32::from(u16_at(b, 0)?),
        u32::from(u16_at(b, 2)?),
        u32::from(u16_at(b, 4)?),
    ))
}

fn cell(p: Place, value: Held<'_>) -> Cell<'_> {
    Cell {
        row: p.0,
        col: p.1,
        style: p.2,
        value,
    }
}

/// The cells of a sheet that hold a value.
pub(super) struct Cells<'a> {
    records: Records<'a>,
    texts: Texts,
    /// Inside how many BOF records: a chart on the sheet has its own, and cells of its own.
    depth: usize,
    /// The numbers left of a record of several: the row, the next column, their formats and bits.
    many: Option<(u32, u32, &'a [u8])>,
    /// The formula whose text comes in a record of its own.
    formula: Option<Place>,
    ended: bool,
}

impl Cells<'_> {
    pub(super) fn next(&mut self) -> Result<Option<Cell<'_>>, Wrong> {
        loop {
            if let Some((row, col, b)) = self.many {
                if let (Some(style), Some(bits)) = (u16_at(b, 0), u32_at(b, 2)) {
                    self.many = Some((row, col.saturating_add(1), b.get(6..).unwrap_or(&[])));
                    let at = (row, col, u32::from(style));
                    return Ok(Some(cell(at, super::number(super::rk(bits)))));
                }
                self.many = None;
            }
            if self.ended {
                return Ok(None);
            }
            // (a stream that ends before the sheet's last record is cut short)
            let (kind, b) = self.records.next()?.ok_or(CUT)?;
            if self.depth != 1 {
                match (kind, self.depth) {
                    (BOF, 0) => {
                        // a worksheet or a macro sheet; a chart's records are its series
                        self.ended = !matches!(u16_at(b, 2), Some(0x10 | 0x40));
                        self.depth = 1;
                    }
                    (_, 0) => return Err(Wrong::Damaged("a sheet does not start where it should")),
                    (BOF, _) => self.depth += 1,
                    (EOF, _) => self.depth -= 1,
                    _ => {}
                }
                continue;
            }
            let value = match kind {
                BOF => {
                    self.depth = 2;
                    continue;
                }
                EOF => {
                    self.ended = true;
                    continue;
                }
                NUMBER => super::number(f64_at(b, 6).ok_or(CUT)?),
                RK => super::number(super::rk(u32_at(b, 6).ok_or(CUT)?)),
                MUL_RK => {
                    let (row, col) = (u16_at(b, 0).ok_or(CUT)?, u16_at(b, 2).ok_or(CUT)?);
                    // (the last column ends the record)
                    let cells = b.get(4..b.len().saturating_sub(2)).ok_or(CUT)?;
                    self.many = Some((u32::from(row), u32::from(col), cells));
                    continue;
                }
                LABEL_SST => Held::Shared(u32_at(b, 6).ok_or(CUT)?),
                LABEL | RSTRING => {
                    let all = self.records.joined(b, CONTINUE)?;
                    Held::Text(self.text(all, 6)?)
                }
                BOOL_ERR => flag(*b.get(6).ok_or(CUT)?, b.get(7) == Some(&1)),
                FORMULA => {
                    self.formula = None;
                    let v = b.get(6..14).ok_or(CUT)?;
                    match (v, u16_at(v, 6)) {
                        // a text, in the next record of its kind; a blank one has none
                        ([0, ..], Some(0xFFFF)) => {
                            self.formula = place(b);
                            continue;
                        }
                        ([1, _, x, ..], Some(0xFFFF)) => flag(*x, false),
                        ([2, _, x, ..], Some(0xFFFF)) => flag(*x, true),
                        (_, Some(0xFFFF)) => continue,
                        _ => super::number(f64_at(v, 0).ok_or(CUT)?),
                    }
                }
                STRING => {
                    let all = self.records.joined(b, CONTINUE)?;
                    let Some(p) = self.formula.take() else { continue };
                    let t = self.text(all, 0)?;
                    if t.is_empty() {
                        continue;
                    }
                    return Ok(Some(cell(p, Held::Text(t))));
                }
                _ => continue,
            };
            return Ok(Some(cell(place(b).ok_or(CUT)?, value)));
        }
    }

    /// The text `from` bytes into a record and those that go on with it.
    fn text(&self, all: Vec<&[u8]>, from: usize) -> Result<Cow<'static, str>, Wrong> {
        let mut p = Pieces::new(all);
        p.skip(from).ok_or(CUT)?;
        let n = usize::from(u16_at(p.take(2).ok_or(CUT)?, 0).ok_or(CUT)?);
        if n == 0 {
            return Ok("".into());
        }
        let t = if self.texts.biff8 {
            let wide = p.take(1).and_then(|f| f.first()).ok_or(CUT)? & 1 != 0;
            p.chars(n, wide)
        } else {
            let mut bytes = Vec::new();
            while bytes.len() < n {
                let rest = p.rest().ok_or(CUT)?;
                let part = rest.get(..n - bytes.len()).unwrap_or(rest);
                bytes.extend_from_slice(part);
                p.at += part.len();
            }
            Some(self.texts.decode(&bytes))
        };
        Ok(Cow::Owned(t.ok_or(CUT)?))
    }
}

fn flag(x: u8, error: bool) -> Held<'static> {
    if error {
        Held::Error(super::error_text(x).into())
    } else {
        Held::Logical(x != 0)
    }
}
