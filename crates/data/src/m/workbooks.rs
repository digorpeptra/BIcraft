//! The workbooks that are not `.xlsx` packages: Excel's binary ones (`.xlsb`, [`xlsb`]), those of
//! Excel 5 to 2003 (`.xls`, [`xls`]) and OpenDocument sheets (`.ods`, [`ods`]). Each reader gives
//! the sheets, shared strings, formats, tables and names `Excel.Workbook` reads of an `.xlsx`, and
//! a walk over a sheet's cells ([`Cells`]) that reads as far as it is asked to; what a cell
//! becomes is decided in one place for all of them (`lib::source::cell_value`). Format notes:
//! `docs/formats/workbooks.md`.
//!
//! Role: parse excel (legacy)

use std::borrow::Cow;
use std::rc::Rc;

use super::lib::source::TableDef;

mod cfb;
pub mod fuzz;
mod ods;
mod pass;
mod xls;
mod xlsb;

/// Why a file is not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wrong {
    /// Protected by a password.
    Locked,
    /// A kind of file that is not read, in plain words.
    Unsupported(&'static str),
    /// Not what its start says it is, or cut short.
    Damaged(&'static str),
    /// It asks for more cells than are read of one sheet.
    TooLarge(&'static str),
}

/// The last row and column a sheet can have, 0-based.
const LAST_ROW: u32 = 1_048_575;
const LAST_COL: u32 = 16_383;

/// The text of an `.xlsx` part whose characters may be written `_x0041_` by their UTF-16 code (`ST_Xstring`,
/// ECMA-376 Part 1, §22.9.2.19): carriage returns above all, and `_x005F_` for an underscore that
/// would start such a form.
pub(crate) fn characters(s: &str) -> Cow<'_, str> {
    // the code of the form that `s` starts with
    let code = |s: &str| {
        let hex = s.strip_prefix("_x")?.get(..5)?.strip_suffix('_')?;
        let digits = hex.bytes().all(|b| b.is_ascii_hexdigit());
        digits.then(|| u16::from_str_radix(hex, 16).ok())?
    };
    let Some(first) = s
        .match_indices("_x")
        .map(|(i, _)| i)
        .find(|i| s.get(*i..).and_then(code).is_some())
    else {
        return Cow::Borrowed(s);
    };
    let (start, mut rest) = s.split_at(first);
    let mut out = start.to_string();
    while let Some(at) = rest.find("_x") {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        // two codes in a row make one character past U+FFFF
        let one = code(from);
        let two = from.get(7..).and_then(code);
        let read = |units: &[u16]| char::decode_utf16(units.iter().copied()).next()?.ok();
        let (c, used) = match (one, two) {
            (Some(a), Some(b)) if a & 0xFC00 == 0xD800 => (read(&[a, b]), 14),
            (Some(a), _) => (read(&[a]), 7),
            (None, _) => (None, 1),
        };
        match c {
            Some(c) => out.push(c),
            None => out.push('_'),
        }
        rest = from.get(if c.is_some() { used } else { 1 }..).unwrap_or_default();
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// What every item of a workbook reads.
#[derive(Default)]
pub(crate) struct Globals {
    pub(crate) sheets: Vec<SheetInfo>,
    pub(crate) shared: Vec<Rc<str>>,
    /// The number format of each cell format.
    pub(crate) formats: Vec<u32>,
    /// The formats the workbook defines, by number.
    pub(crate) codes: Vec<(u32, String)>,
    pub(crate) date1904: bool,
    pub(crate) names: Vec<Name>,
}

pub(crate) struct SheetInfo {
    pub(crate) name: String,
    pub(crate) hidden: bool,
}

/// A defined name that is one range of one sheet.
pub(crate) struct Name {
    pub(crate) name: String,
    pub(crate) hidden: bool,
    /// The sheet it belongs to, by its place among the sheets.
    pub(crate) local: Option<usize>,
    /// The range as a formula writes it (`'Sheet 1'!$A$1:$B$4`).
    pub(crate) text: String,
}

/// A workbook read as far as its [`Globals`]; its sheets are read when asked for.
pub(crate) enum Other {
    Xls(xls::Xls),
    Xlsb(xlsb::Xlsb),
    Ods(ods::Ods),
}

impl Other {
    /// A walk over the cells of a sheet, by its place among [`Globals::sheets`].
    pub(crate) fn cells(&self, sheet: usize) -> Option<Cells<'_>> {
        Some(Cells {
            of: match self {
                Other::Xls(b) => Of::Xls(b.cells(sheet)?),
                Other::Xlsb(b) => Of::Xlsb(b.cells(sheet)?),
                Other::Ods(b) => Of::Ods(Box::new(b.cells(sheet)?)),
            },
            wrong: None,
        })
    }

    /// The tables of a sheet.
    pub(crate) fn tables(&self, sheet: usize) -> Vec<TableDef> {
        match self {
            Other::Xls(b) => b.tables(sheet),
            Other::Xlsb(b) => b.tables(sheet),
            Other::Ods(b) => b.tables(sheet),
        }
    }
}

/// Whether bytes are for [`open_bytes`]: a compound file, or records with no container.
pub(crate) fn is_binary(bytes: &[u8]) -> bool {
    cfb::is_compound(bytes) || xls::is_stream(bytes)
}

/// Opens a workbook that is no ZIP package ([`is_binary`]).
pub(crate) fn open_bytes(bytes: &[u8]) -> Result<(Globals, Other), Wrong> {
    let (g, b) = xls::open(bytes)?;
    Ok((g, Other::Xls(b)))
}

/// Opens a workbook held in a package that is not an `.xlsx`; the package comes back when it is
/// none of those read here. `budget`: the bytes repeated cells may add to a sheet.
pub(crate) fn open_package(
    pkg: bicraft_opc::Package,
    budget: u64,
) -> Result<Result<(Globals, Other), bicraft_opc::Package>, Wrong> {
    if xlsb::is_one(&pkg) {
        let (g, b) = xlsb::open(pkg)?;
        return Ok(Ok((g, Other::Xlsb(b))));
    }
    if ods::is_one(&pkg)? {
        let (g, b) = ods::open(&pkg, budget)?;
        return Ok(Ok((g, Other::Ods(b))));
    }
    Ok(Err(pkg))
}

/// A cell that holds a value.
#[derive(Debug, PartialEq)]
pub(crate) struct Cell<'a> {
    /// 0-based.
    pub(crate) row: u32,
    pub(crate) col: u32,
    /// An index into [`Globals::formats`].
    pub(crate) style: u32,
    pub(crate) value: Held<'a>,
}

/// What a cell holds.
#[derive(Debug, PartialEq)]
pub(crate) enum Held<'a> {
    Number(f64),
    /// A number as the file writes it.
    Digits(Cow<'a, str>),
    /// A date or a date and time, as ISO 8601 writes them.
    Moment(Cow<'a, str>),
    Logical(bool),
    /// An index into [`Globals::shared`].
    Shared(u32),
    Text(Cow<'a, str>),
    /// An error, as a cell shows it.
    Error(Cow<'a, str>),
}

/// The cells of a sheet that hold a value, in the file's order.
pub(crate) struct Cells<'a> {
    of: Of<'a>,
    wrong: Option<Wrong>,
}

enum Of<'a> {
    Xls(xls::Cells<'a>),
    Xlsb(xlsb::Cells<'a>),
    Ods(Box<ods::Cells<'a>>),
}

impl Cells<'_> {
    /// Why the walk ended before the sheet did.
    pub(crate) fn wrong(&self) -> Option<&Wrong> {
        self.wrong.as_ref()
    }

    pub(crate) fn next(&mut self) -> Option<Cell<'_>> {
        if self.wrong.is_some() {
            return None;
        }
        let read = match &mut self.of {
            Of::Xls(c) => c.next(),
            Of::Xlsb(c) => c.next(),
            Of::Ods(c) => c.next(),
        };
        match read {
            Ok(c) => c,
            Err(w) => {
                self.wrong = Some(w);
                None
            }
        }
    }
}

/// `n` as a workbook's XML writes it: its 15 significant digits when they give it back, else 17.
pub(crate) fn digits(n: f64, out: &mut String) {
    use std::fmt::Write;
    let from = out.len();
    if n.fract() == 0.0 && n.abs() < 1e15 {
        // (the integers a double holds exactly; -0 is 0)
        let _ = write!(out, "{}", n as i64);
        return;
    }
    // the shortest text that gives `n` back
    let _ = write!(out, "{n:E}");
    let short = out.get(from..).unwrap_or("");
    let mantissa = short.split('E').next().unwrap_or("");
    if mantissa.bytes().filter(u8::is_ascii_digit).count() > 15 {
        out.truncate(from);
        let _ = write!(out, "{n:.16E}");
    }
}

/// The error of an error code ([MS-XLS] 2.5.10, [MS-XLSB] 2.5.98.2).
fn error_text(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        0x2B => "#GETTING_DATA",
        _ => "#N/A",
    }
}

/// A number held in 30 bits ([MS-XLS] 2.5.217): a whole number or a double's highest bits, the
/// value itself or its hundredfold.
fn rk(bits: u32) -> f64 {
    let n = if bits & 2 != 0 {
        f64::from((bits as i32) >> 2)
    } else {
        f64::from_bits(u64::from(bits & !3) << 32)
    };
    if bits & 1 != 0 { n / 100.0 } else { n }
}

/// A double, or the error Excel shows for one that is no number.
fn number(n: f64) -> Held<'static> {
    if n.is_finite() {
        Held::Number(n)
    } else {
        Held::Error("#NUM!".into())
    }
}

/// `name`'s range as a formula writes it; a range that has every row or every column of a sheet
/// (`last`: the format's last row and column) is one of whole columns or whole rows.
fn range_text(sheet: &str, rows: (u32, u32), cols: (u32, u32), last: (u32, u32)) -> String {
    let col = |c: u32| {
        let (mut c, mut s) = (c.min(LAST_COL) + 1, Vec::new());
        while c > 0 {
            s.push(char::from(b'A' + ((c - 1) % 26) as u8));
            c = (c - 1) / 26;
        }
        s.iter().rev().collect::<String>()
    };
    let sheet = sheet.replace('\'', "''");
    let row = |r: u32| u64::from(r) + 1;
    if rows == (0, last.0) {
        let c1 = if cols == (0, last.1) { LAST_COL } else { cols.1 };
        return format!("'{sheet}'!${}:${}", col(cols.0), col(c1));
    }
    if cols == (0, last.1) {
        return format!("'{sheet}'!${}:${}", row(rows.0), row(rows.1));
    }
    format!(
        "'{sheet}'!${}${}:${}${}",
        col(cols.0),
        row(rows.0),
        col(cols.1),
        row(rows.1)
    )
}

/// The name a built-in name's number stands for ([MS-XLS] 2.4.150), as `.xlsx` writes it.
fn builtin_name(code: u32) -> Option<&'static str> {
    Some(match code {
        0x00 => "_xlnm.Consolidate_Area",
        0x01 => "_xlnm.Auto_Open",
        0x02 => "_xlnm.Auto_Close",
        0x03 => "_xlnm.Extract",
        0x04 => "_xlnm.Database",
        0x05 => "_xlnm.Criteria",
        0x06 => "_xlnm.Print_Area",
        0x07 => "_xlnm.Print_Titles",
        0x08 => "_xlnm.Recorder",
        0x09 => "_xlnm.Data_Form",
        0x0A => "_xlnm.Auto_Activate",
        0x0B => "_xlnm.Auto_Deactivate",
        0x0C => "_xlnm.Sheet_Title",
        0x0D => "_xlnm._FilterDatabase",
        _ => return None,
    })
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    let b = b.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(b.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let b = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(b.try_into().ok()?))
}

fn f64_at(b: &[u8], at: usize) -> Option<f64> {
    let b = b.get(at..at.checked_add(8)?)?;
    Some(f64::from_le_bytes(b.try_into().ok()?))
}

/// The text of UTF-16 bytes, little end first.
fn utf16(b: &[u8]) -> String {
    let units = b.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c));
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}
