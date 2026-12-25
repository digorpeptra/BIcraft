//! Excel's binary workbooks ([MS-XLSB]): the package of an `.xlsx`, its workbook, sheets, shared
//! strings, styles and tables written as records.
//!
//! Role: parse excel row

use std::collections::HashMap;
use std::rc::Rc;

use super::{Cell, Globals, Held, Name, SheetInfo, Wrong, f64_at, u16_at, u32_at};
use crate::m::lib::source::{TableDef, find_part, rels};

// the records read ([MS-XLSB] 2.3.1)
const ROW: u32 = 0;
const CELL_RK: u32 = 2;
const CELL_ERROR: u32 = 3;
const CELL_BOOL: u32 = 4;
const CELL_REAL: u32 = 5;
const CELL_ST: u32 = 6;
const CELL_ISST: u32 = 7;
const FORMULA_STRING: u32 = 8;
const FORMULA_NUM: u32 = 9;
const FORMULA_BOOL: u32 = 10;
const FORMULA_ERROR: u32 = 11;
const SST_ITEM: u32 = 19;
const NAME: u32 = 39;
const FORMAT: u32 = 44;
const XF: u32 = 47;
const CELL_RICH: u32 = 62;
const SHEET_DATA: u32 = 145;
const END_SHEET_DATA: u32 = 146;
const WORKBOOK: u32 = 153;
const SHEET: u32 = 156;
const LIST: u32 = 343;
const LIST_COLUMN: u32 = 347;
const LINK_BOOK: u32 = 355;
const LINK_SELF: u32 = 357;
const LINK_SAME: u32 = 358;
const LINK_ADDIN: u32 = 667;
const EXTERN_SHEET: u32 = 362;
const CELL_FORMATS: u32 = 617;
const END_CELL_FORMATS: u32 = 618;

const CUT: Wrong = Wrong::Damaged("a record of the workbook is cut short");

const LAST: (u32, u32) = (super::LAST_ROW, super::LAST_COL);

/// The records of a part ([MS-XLSB] 2.1.4): each one's kind and data.
struct Records<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Records<'a> {
    fn new(data: &'a [u8]) -> Self {
        Records { data, at: 0 }
    }

    /// A number of at most `most` bytes of 7 bits, the lowest first.
    fn number(&mut self, most: u32) -> Option<u32> {
        let mut n = 0;
        for i in 0..most {
            let b = *self.data.get(self.at)?;
            self.at += 1;
            n |= u32::from(b & 0x7F) << (7 * i);
            if b & 0x80 == 0 {
                break;
            }
        }
        Some(n)
    }

    fn next(&mut self) -> Result<Option<(u32, &'a [u8])>, Wrong> {
        let Some(kind) = self.number(2) else {
            return Ok(None);
        };
        let len = self.number(4).ok_or(CUT)? as usize;
        let body = self.data.get(self.at..self.at.saturating_add(len)).ok_or(CUT)?;
        self.at = self.at.saturating_add(len);
        Ok(Some((kind, body)))
    }
}

/// The text at `*at` after its length in characters, `*at` moved past it; one that is not there
/// (a length of all ones) is empty.
fn text(b: &[u8], at: &mut usize) -> Option<String> {
    let n = u32_at(b, *at)?;
    let from = at.checked_add(4)?;
    let len = if n == u32::MAX {
        0
    } else {
        (n as usize).checked_mul(2)?
    };
    let end = from.checked_add(len)?;
    *at = end;
    Some(super::utf16(b.get(from..end)?))
}

const BOOK: &str = "xl/workbook.bin";

pub(super) fn is_one(pkg: &bicraft_opc::Package) -> bool {
    find_part(pkg, BOOK).is_some()
}

pub(crate) struct Xlsb {
    pkg: bicraft_opc::Package,
    /// Each sheet's part.
    paths: Vec<Option<String>>,
}

fn part<'p>(pkg: &'p bicraft_opc::Package, name: &str) -> Option<&'p [u8]> {
    find_part(pkg, name).map(|p| &*p.data)
}

pub(super) fn open(pkg: bicraft_opc::Package) -> Result<(Globals, Xlsb), Wrong> {
    let mut g = Globals::default();
    let mut paths = Vec::new();
    let links = rels(&pkg, "xl/_rels/workbook.bin.rels", "xl");
    // (a part is one sheet's: no file is read as many times as it says so)
    let mut parts: HashMap<&str, &str> = links.iter().map(|(i, p)| (i.as_str(), p.as_str())).collect();
    // which supporting links are this workbook, and the sheets of each entry of their table
    let mut own: Vec<bool> = Vec::new();
    let mut table: Vec<(u32, u32, u32)> = Vec::new();
    let mut names: Vec<&[u8]> = Vec::new();
    let mut r = Records::new(part(&pkg, BOOK).unwrap_or(&[]));
    while let Some((kind, b)) = r.next()? {
        match kind {
            WORKBOOK => g.date1904 = b.first().is_some_and(|f| f & 1 != 0),
            SHEET => {
                let mut at = 8;
                let id = text(b, &mut at).ok_or(CUT)?;
                let name = text(b, &mut at).ok_or(CUT)?;
                g.sheets.push(SheetInfo {
                    name,
                    hidden: u32_at(b, 0) != Some(0),
                });
                paths.push(parts.remove(id.as_str()).map(str::to_string));
            }
            LINK_BOOK | LINK_SELF | LINK_SAME | LINK_ADDIN => own.push(kind == LINK_SELF),
            EXTERN_SHEET => {
                for x in b.get(4..).unwrap_or(&[]).as_chunks::<12>().0 {
                    if let (Some(l), Some(a), Some(b)) = (u32_at(x, 0), u32_at(x, 4), u32_at(x, 8)) {
                        table.push((l, a, b));
                    }
                }
            }
            NAME => names.push(b),
            _ => {}
        }
    }
    let sheet_of = |i: u16| {
        let (link, from, to) = *table.get(usize::from(i))?;
        let own = own.get(link as usize).copied().unwrap_or(false);
        g.sheets.get(from as usize).filter(|_| own && from == to)
    };
    let found: Vec<Name> = names
        .into_iter()
        .filter_map(|b| {
            let (n, sheet, rows, cols) = name(b)?;
            let text = super::range_text(&sheet_of(sheet)?.name, rows, cols, LAST);
            Some(Name { text, ..n })
        })
        .collect();
    g.names = found;
    let named = |end: &str| {
        let hit = links.iter().find(|(_, p)| p.to_ascii_lowercase().ends_with(end));
        hit.and_then(|(_, p)| part(&pkg, p)).unwrap_or(&[])
    };
    let mut r = Records::new(named("sharedstrings.bin"));
    while let Some((kind, b)) = r.next()? {
        if kind == SST_ITEM {
            // (the runs of its formats and its phonetic text come after it)
            g.shared.push(Rc::from(text(b, &mut 1).ok_or(CUT)?));
        }
    }
    let mut r = Records::new(named("styles.bin"));
    let mut cells = false;
    while let Some((kind, b)) = r.next()? {
        match kind {
            FORMAT => {
                let id = u32::from(u16_at(b, 0).ok_or(CUT)?);
                g.codes.push((id, text(b, &mut 2).ok_or(CUT)?));
            }
            CELL_FORMATS | END_CELL_FORMATS => cells = kind == CELL_FORMATS,
            XF if cells => g.formats.push(u32::from(u16_at(b, 2).ok_or(CUT)?)),
            _ => {}
        }
    }
    Ok((g, Xlsb { pkg, paths }))
}

type Span = (u32, u32);

/// A defined name that is one reference to a range ([MS-XLSB] 2.4.718), its place among the
/// external sheets, its rows and its columns.
fn name(b: &[u8]) -> Option<(Name, u16, Span, Span)> {
    let flags = u32_at(b, 0)?;
    if flags & 0x000E != 0 {
        return None;
    }
    let mut at = 9;
    let name = text(b, &mut at)?;
    // a built-in name is written as text ([MS-XLSB] 2.4.718), with or without its prefix
    let name = if flags & 0x20 != 0 && !name.starts_with("_xlnm.") {
        format!("_xlnm.{name}")
    } else {
        name
    };
    let len = u32_at(b, at)? as usize;
    let f = b.get(at + 4..(at + 4).checked_add(len)?)?;
    let col = |at: usize| u16_at(f, at).map(|c| u32::from(c & 0x3FFF));
    let (rows, cols) = match (f.first()? & 0x9F, f.len()) {
        (0x1A, 9) => ((u32_at(f, 3)?, u32_at(f, 3)?), (col(7)?, col(7)?)),
        (0x1B, 15) => ((u32_at(f, 3)?, u32_at(f, 7)?), (col(11)?, col(13)?)),
        _ => return None,
    };
    let local = u32_at(b, 5)?;
    Some((
        Name {
            name,
            hidden: flags & 1 != 0,
            local: (local != u32::MAX).then_some(local as usize),
            text: String::new(),
        },
        u16_at(f, 1)?,
        rows,
        cols,
    ))
}

impl Xlsb {
    fn path(&self, sheet: usize) -> Option<&str> {
        self.paths.get(sheet)?.as_deref()
    }

    pub(super) fn cells(&self, sheet: usize) -> Option<Cells<'_>> {
        Some(Cells {
            records: Records::new(part(&self.pkg, self.path(sheet)?)?),
            within: false,
            row: 0,
        })
    }

    pub(super) fn tables(&self, sheet: usize) -> Vec<TableDef> {
        let Some((dir, file)) = self.path(sheet).and_then(|p| p.rsplit_once('/')) else {
            return Vec::new();
        };
        rels(&self.pkg, &format!("{dir}/_rels/{file}.rels"), dir)
            .iter()
            .filter(|(_, p)| p.to_ascii_lowercase().contains("tables/"))
            .filter_map(|(_, p)| table(part(&self.pkg, p)?))
            .collect()
    }
}

/// The table of a part ([MS-XLSB] 2.4.100).
fn table(b: &[u8]) -> Option<TableDef> {
    let mut r = Records::new(b);
    let mut found: Option<TableDef> = None;
    while let Ok(Some((kind, b))) = r.next() {
        match (kind, &mut found) {
            (LIST, None) => {
                let at = |i: usize| u32_at(b, 4 * i).map(|n| n as usize);
                // (after the range: 48 bytes of properties)
                let mut from = 64;
                let name = text(b, &mut from)?;
                let shown = text(b, &mut from)?;
                found = Some(TableDef {
                    headless: (at(6)? == 0).then(Vec::new),
                    name: if shown.is_empty() { name } else { shown },
                    from: (at(0)?, at(2)?),
                    to: (at(1)?, at(3)?),
                });
            }
            (LIST_COLUMN, Some(t)) => {
                if let Some(names) = &mut t.headless {
                    let mut from = 24;
                    let name = text(b, &mut from)?;
                    let caption = text(b, &mut from)?;
                    names.push(if caption.is_empty() { name } else { caption });
                }
            }
            _ => {}
        }
    }
    found
}

/// The cells of a sheet that hold a value.
pub(super) struct Cells<'a> {
    records: Records<'a>,
    /// In the sheet's rows.
    within: bool,
    row: u32,
}

impl Cells<'_> {
    pub(super) fn next(&mut self) -> Result<Option<Cell<'_>>, Wrong> {
        loop {
            let Some((kind, b)) = self.records.next()? else {
                // (a chart sheet has no rows)
                return if self.within { Err(CUT) } else { Ok(None) };
            };
            if !self.within {
                self.within = kind == SHEET_DATA;
                continue;
            }
            let value = match kind {
                END_SHEET_DATA => {
                    self.records.at = self.records.data.len();
                    self.within = false;
                    return Ok(None);
                }
                ROW => {
                    self.row = u32_at(b, 0).filter(|r| *r <= super::LAST_ROW).ok_or(CUT)?;
                    continue;
                }
                CELL_RK => super::number(super::rk(u32_at(b, 8).ok_or(CUT)?)),
                CELL_REAL | FORMULA_NUM => super::number(f64_at(b, 8).ok_or(CUT)?),
                CELL_BOOL | FORMULA_BOOL => Held::Logical(*b.get(8).ok_or(CUT)? != 0),
                CELL_ERROR | FORMULA_ERROR => Held::Error(super::error_text(*b.get(8).ok_or(CUT)?).into()),
                CELL_ISST => Held::Shared(u32_at(b, 8).ok_or(CUT)?),
                CELL_ST => Held::Text(text(b, &mut 8).ok_or(CUT)?.into()),
                CELL_RICH => Held::Text(text(b, &mut 9).ok_or(CUT)?.into()),
                FORMULA_STRING => {
                    let t = text(b, &mut 8).ok_or(CUT)?;
                    if t.is_empty() {
                        continue;
                    }
                    Held::Text(t.into())
                }
                _ => continue,
            };
            let col = u32_at(b, 0).filter(|c| *c <= super::LAST_COL).ok_or(CUT)?;
            return Ok(Some(Cell {
                row: self.row,
                col,
                style: u32_at(b, 4).ok_or(CUT)? & 0xFF_FFFF,
                value,
            }));
        }
    }
}
